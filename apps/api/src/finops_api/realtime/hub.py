"""Realtime hub channel-key derivation and cross-instance transport.

This module is the realtime fan-out core of the inbound adapter's ``/ws/chat``
surface (design Flow 4). It is built in two layers:

* **Channel keys** — the pure, deterministic topic-naming functions
  :func:`channel_key` (the DM ``Channel_Key``) and :func:`bridge_topic` (the
  documented ``chat:bridge:<tenant_id>`` convention). They perform no I/O and
  derive a stable topic from participant/tenant identity alone.
* **Transport** — :class:`ConnectionManager`, which tracks the WebSocket
  connections a single Inbound_Adapter instance currently holds and the topics
  each is subscribed to so a published message can be delivered locally; and
  :class:`RedisFanout`, the ``redis.asyncio`` pub/sub adapter that fans a
  message out to every instance sharing the broker.

Layered on top of that transport infrastructure are the **hub error types**
(:class:`HubError` and its :class:`AuthenticationError`,
:class:`ValidationError`, :class:`AuthorizationError` subclasses), the
**authentication boundary** (:func:`authenticate_envelope`, which decodes the
envelope's bearer token through the reused ``Auth_Guard`` into a
:class:`~finops_api.auth.TenantContext`), the **envelope validation** of
scope/routing, and the side-effecting **message handlers**
(:func:`handle_bridge`, :func:`handle_dm`) plus the top-level
:func:`dispatch`. The :class:`RealtimeHub` class binds the registry, catalog,
fan-out, and connection manager together so the ``/ws/chat`` perimeter (task
12.2) can drive the whole flow through one object while tests can also exercise
the module-level functions directly.

Two security invariants govern the handlers: the acting identity
(``sender_id``/``tenant_id``/``scopes``) is derived **only** from the resolved
:class:`~finops_api.auth.TenantContext`, never from client-supplied envelope
fields (Requirement 7.3); and the durable record is always persisted **before**
the message is published or delivered, while rejected (unauthenticated or
invalid) messages persist nothing and produce no routing or delivery
(Requirement 11.5). DM ciphertext is stored verbatim and never decrypted,
transformed, or logged in plaintext (Requirements 10.2, 10.3).

No Redis connection is opened at import time: :class:`RedisFanout` builds its
client lazily from the ``REDIS_URL`` environment variable (or an injected
client) and only contacts the broker when a method is awaited.
"""

from __future__ import annotations

import json
import os
from typing import Any

import redis.asyncio as redis
from fastapi import HTTPException, WebSocket
from sqlalchemy import insert

from finops_api.auth import TenantContext, _resolve_tenant_context
from finops_api.db.config import EngineRegistry
from finops_api.db.connection_resolver import resolve_connection
from finops_api.db.tables import bridge_messages, internal_dms
from finops_api.realtime.models import BRIDGE_SCOPE, DM_SCOPE, ChatEnvelope
from sqlalchemy.ext.asyncio import AsyncEngine

__all__ = [
    "channel_key",
    "bridge_topic",
    "ConnectionManager",
    "RedisFanout",
    "REDIS_URL_ENV",
    "DEFAULT_REDIS_URL",
    "HubError",
    "AuthenticationError",
    "ValidationError",
    "AuthorizationError",
    "authenticate_envelope",
    "handle_bridge",
    "handle_dm",
    "dispatch",
    "RealtimeHub",
]

#: Environment variable holding the Redis ``redis://host:port`` URL used for
#: cross-instance pub/sub fan-out.
REDIS_URL_ENV = "REDIS_URL"

#: Default Redis URL so local development needs no configuration. Matches the
#: env-with-default pattern used by the other outbound adapters; no connection
#: is opened until a :class:`RedisFanout` method is awaited.
DEFAULT_REDIS_URL = "redis://localhost:6379"


def channel_key(user_id_a: str, user_id_b: str) -> str:
    """Derive the deterministic DM ``Channel_Key`` for a participant pair.

    The two participant UUID strings are sorted in ascending lexicographic order
    and joined as ``chat:dm:<lo>:<hi>``. Sorting before joining makes the key
    **order-independent** — ``channel_key(x, y) == channel_key(y, x)`` — so the
    same conversation resolves to one stable topic regardless of who sends
    first, and **injective on unordered pairs** so distinct pairs yield distinct
    keys (Requirements 9.1, 9.2, 9.3).

    This function is pure and performs no I/O.

    Args:
        user_id_a: One participant's user-id UUID string.
        user_id_b: The other participant's user-id UUID string.

    Returns:
        The channel topic of the form ``chat:dm:<lo>:<hi>`` where ``(lo, hi)``
        are the two ids sorted ascending.
    """
    lo, hi = sorted((user_id_a, user_id_b))
    return f"chat:dm:{lo}:{hi}"


def bridge_topic(tenant_id: str) -> str:
    """Return the bridge pub/sub topic for a tenant.

    Follows the documented internal convention ``chat:bridge:<tenant_id>`` so a
    bridge-scoped message fans out to every Inbound_Adapter instance holding a
    bridge participant for that tenant. Pure; performs no I/O.

    Args:
        tenant_id: The resolved tenant identifier the bridge message belongs to.

    Returns:
        The bridge topic string ``chat:bridge:<tenant_id>``.
    """
    return f"chat:bridge:{tenant_id}"


class ConnectionManager:
    """Tracks the WebSocket connections this instance holds and their topics.

    A single Inbound_Adapter instance may hold several live sockets — including
    multiple concurrent connections for the same ``user_id`` — and each socket
    subscribes to the topics relevant to its participant. This manager maintains
    the bookkeeping needed to deliver a published message to every locally
    connected participant subscribed to a topic (Requirements 11.3, 11.7), and
    to tear that bookkeeping down cleanly on disconnect.

    The mappings are kept mutually consistent: ``user_id`` → sockets,
    ``topic`` → sockets, and the reverse socket → topics index used to
    unregister a socket without knowing its topics up front.
    """

    def __init__(self) -> None:
        # user_id -> set of that user's currently held sockets.
        self._user_connections: dict[str, set[WebSocket]] = {}
        # topic -> set of sockets subscribed to that topic (local delivery set).
        self._topic_connections: dict[str, set[WebSocket]] = {}
        # socket -> set of topics it is subscribed to (reverse index).
        self._connection_topics: dict[WebSocket, set[str]] = {}

    async def register(self, user_id: str, ws: WebSocket, topics: set[str]) -> None:
        """Record a held socket and the topics it subscribes to.

        Adds ``ws`` to ``user_id``'s connection set and to the local delivery
        set of each topic in ``topics``. Registering more topics for an already
        registered socket extends its subscriptions rather than replacing them,
        and multiple sockets per ``user_id`` are tracked independently.

        Args:
            user_id: The participant the socket belongs to (resolved identity).
            ws: The live WebSocket connection.
            topics: The topics this socket should receive local delivery for.
        """
        self._user_connections.setdefault(user_id, set()).add(ws)
        subscribed = self._connection_topics.setdefault(ws, set())
        subscribed.update(topics)
        for topic in topics:
            self._topic_connections.setdefault(topic, set()).add(ws)

    async def unregister(self, user_id: str, ws: WebSocket) -> None:
        """Remove a socket and all of its topic subscriptions.

        Drops ``ws`` from ``user_id``'s connection set and from every topic it
        was subscribed to, pruning now-empty user and topic entries so the
        manager holds no dangling references after a disconnect. Safe to call
        for a socket that is not currently registered.

        Args:
            user_id: The participant the socket belonged to.
            ws: The WebSocket connection being torn down.
        """
        connections = self._user_connections.get(user_id)
        if connections is not None:
            connections.discard(ws)
            if not connections:
                del self._user_connections[user_id]

        for topic in self._connection_topics.pop(ws, set()):
            subscribers = self._topic_connections.get(topic)
            if subscribers is not None:
                subscribers.discard(ws)
                if not subscribers:
                    del self._topic_connections[topic]

    async def deliver_local(self, topic: str, message: dict[str, Any]) -> None:
        """Send ``message`` to every locally held socket subscribed to ``topic``.

        Iterates over a snapshot of the topic's subscriber set so a concurrent
        registration or disconnect during delivery does not disturb the loop.
        A topic with no local subscribers is a no-op.

        Args:
            topic: The topic the message was published on.
            message: The JSON-serializable frame to deliver to each subscriber.
        """
        for ws in list(self._topic_connections.get(topic, ())):
            await ws.send_json(message)


def _redis_url() -> str:
    """Return the configured Redis URL, falling back to the default.

    An unset or empty :data:`REDIS_URL_ENV` resolves to
    :data:`DEFAULT_REDIS_URL`. Reading the URL does not open a connection.
    """
    return os.environ.get(REDIS_URL_ENV) or DEFAULT_REDIS_URL


class RedisFanout:
    """``redis.asyncio`` pub/sub adapter for cross-instance message fan-out.

    Each Inbound_Adapter instance owns one :class:`RedisFanout` over a shared
    broker. Publishing a message sends it to every instance subscribed to the
    topic (Requirements 11.1, 11.3, 11.4); while an instance holds a connection
    for a participant it keeps a subscription to that participant's relevant
    topics (Requirement 11.2). Publishing to a topic with no subscribers is a
    normal Redis no-op and completes without raising (Requirement 11.6).

    The underlying client is injectable so tests can pass a fake broker; when
    none is supplied it is built lazily from :data:`REDIS_URL_ENV`. The client
    is constructed without contacting Redis — no connection is opened until a
    method is awaited.
    """

    def __init__(self, client: redis.Redis | None = None) -> None:
        """Create the fan-out adapter over an injected or default client.

        Args:
            client: An optional ``redis.asyncio.Redis`` client (e.g. a fake for
                tests). When ``None``, a client is built from the ``REDIS_URL``
                environment variable; building it does not open a connection.
        """
        self._client: redis.Redis = (
            client if client is not None else redis.Redis.from_url(_redis_url())
        )
        # Lazily created on first subscribe so a publish-only instance never
        # allocates a pub/sub object.
        self._pubsub: Any = None
        # Topics this instance is currently subscribed to (idempotency guard).
        self._subscribed: set[str] = set()

    @property
    def client(self) -> redis.Redis:
        """The underlying ``redis.asyncio`` client (injected or default-built)."""
        return self._client

    @property
    def pubsub(self) -> Any:
        """The lazily created pub/sub object, or ``None`` before first subscribe."""
        return self._pubsub

    @property
    def subscribed_topics(self) -> frozenset[str]:
        """An immutable snapshot of the topics currently subscribed to."""
        return frozenset(self._subscribed)

    async def publish(self, topic: str, message: dict[str, Any]) -> None:
        """Publish a JSON-serialized message to ``topic``.

        The message dict is serialized with ``json.dumps`` before publishing.
        Publishing to a topic that no instance is subscribed to is a normal
        Redis no-op (it simply reports zero receivers) and completes cleanly
        without raising a delivery error (Requirement 11.6).

        Args:
            topic: The derived topic — a ``Channel_Key`` for a DM or
                ``chat:bridge:<tenant_id>`` for a bridge message.
            message: The JSON-serializable message to fan out.
        """
        await self._client.publish(topic, json.dumps(message))

    async def subscribe(self, topic: str) -> None:
        """Subscribe this instance to ``topic`` via pub/sub.

        Creates the pub/sub object on first use and tracks subscribed topics so
        repeated subscriptions to the same topic are idempotent (one broker
        subscription per relevant topic while a connection is open,
        Requirement 11.2).

        Args:
            topic: The topic to subscribe to.
        """
        if self._pubsub is None:
            self._pubsub = self._client.pubsub()
        if topic not in self._subscribed:
            await self._pubsub.subscribe(topic)
            self._subscribed.add(topic)

    async def unsubscribe(self, topic: str) -> None:
        """Unsubscribe this instance from ``topic``.

        A no-op when nothing has been subscribed yet or ``topic`` is not
        currently subscribed, so it is safe to call during connection teardown
        regardless of state.

        Args:
            topic: The topic to drop the subscription for.
        """
        if self._pubsub is None or topic not in self._subscribed:
            return
        await self._pubsub.unsubscribe(topic)
        self._subscribed.discard(topic)


# ---------------------------------------------------------------------------
# Hub error types
# ---------------------------------------------------------------------------
#
# The ``/ws/chat`` surface is not GraphQL, so the hub raises its own small
# exception hierarchy rather than reusing the GraphQL ``Authorization_Error``.
# A rejection at any of the three gates (authentication, validation,
# authorization) is signalled by raising one of these and, per Requirement
# 11.5, leaves no durable record, performs no routing, and delivers nothing.


class HubError(Exception):
    """Base class for every realtime-hub rejection.

    Raising any :class:`HubError` aborts the dispatch before (or without) any
    persistence, publication, or local delivery, so a rejected envelope never
    produces a side effect.
    """


class AuthenticationError(HubError):
    """The envelope's bearer token is missing, malformed, or invalid.

    Raised by :func:`authenticate_envelope` when the ``authentication_token`` is
    empty or when the reused ``Auth_Guard`` rejects it. The hub performs no
    routing, delivery, or persistence for an unauthenticated envelope
    (Requirement 7.2).
    """


class ValidationError(HubError):
    """The envelope's scope or scope-required routing/payload is invalid.

    Raised when ``scope`` is neither ``"bridge"`` nor ``"dm"``, when the
    scope-required routing key is missing/empty, or when a ``dm`` envelope omits
    a non-empty ``payload.encrypted_payload`` (Requirements 7.4, 7.5, 10.4). A
    validation failure produces no side effects.
    """


class AuthorizationError(HubError):
    """The authenticated sender may not act on the requested target.

    Raised by :func:`handle_bridge` when ``routing.tenant_id`` does not equal the
    authenticated ``ctx.tenant_id`` (the bridge tenant boundary, Requirement
    8.3). Nothing is persisted or routed.
    """


# ---------------------------------------------------------------------------
# Authentication
# ---------------------------------------------------------------------------


def authenticate_envelope(envelope: ChatEnvelope) -> TenantContext:
    """Resolve the acting :class:`TenantContext` from the envelope's token.

    Decodes ``envelope.authentication_token`` through the reused ``Auth_Guard``
    (:func:`~finops_api.auth._resolve_tenant_context`) and returns the resolved
    :class:`~finops_api.auth.TenantContext`. The acting identity
    (``user_id``/``tenant_id``/``scopes``) is taken **only** from this context;
    no client-supplied envelope field ever contributes to it (Requirement 7.3).

    A missing/empty token is rejected without ever calling the guard. A token
    the guard rejects — bad signature, malformed claims, expiry, or a server
    misconfiguration surfaced as an :class:`~fastapi.HTTPException` — is wrapped
    as an :class:`AuthenticationError` so the caller can reject the envelope with
    no side effects (Requirement 7.2).

    Args:
        envelope: The parsed, typed chat envelope carrying the bearer token.

    Returns:
        The authenticated :class:`~finops_api.auth.TenantContext`.

    Raises:
        AuthenticationError: If the token is missing/empty, malformed, or
            otherwise rejected by the guard.
    """
    token = envelope.authentication_token
    if not token:
        raise AuthenticationError("missing authentication token")
    try:
        return _resolve_tenant_context(token)
    except HTTPException as exc:
        # The guard's 401/403/500 are all surfaced as a single hub-level
        # authentication rejection; the detail is kept generic so no token
        # material is echoed back.
        raise AuthenticationError("invalid authentication token") from exc


# ---------------------------------------------------------------------------
# Envelope validation
# ---------------------------------------------------------------------------


def _validate_scope_and_routing(envelope: ChatEnvelope) -> None:
    """Reject an envelope with an unsupported scope or missing routing key.

    The ``scope`` must be :data:`~finops_api.realtime.models.BRIDGE_SCOPE` or
    :data:`~finops_api.realtime.models.DM_SCOPE`, and the scope-required routing
    key (``tenant_id`` for bridge, ``recipient_user_id`` for dm) must be present
    and a non-empty string (Requirements 7.4, 7.5). Validation is pure — it
    performs no persistence, publication, or delivery.

    Args:
        envelope: The authenticated envelope to validate.

    Raises:
        ValidationError: If the scope is unsupported or the routing key is
            absent/empty.
    """
    if envelope.scope not in (BRIDGE_SCOPE, DM_SCOPE):
        raise ValidationError(f"unsupported scope: {envelope.scope!r}")

    routing_value = envelope.routing_value()
    if not isinstance(routing_value, str) or not routing_value:
        raise ValidationError(f"{envelope.scope} requires non-empty routing.{envelope.routing_key}")


# ---------------------------------------------------------------------------
# Message handlers
# ---------------------------------------------------------------------------


async def handle_bridge(
    registry: EngineRegistry,
    catalog: AsyncEngine,
    fanout: RedisFanout,
    ctx: TenantContext,
    envelope: ChatEnvelope,
) -> None:
    """Persist then fan out a ``bridge``-scoped message for a tenant.

    Enforces the bridge tenant boundary first: when ``routing.tenant_id`` does
    not equal ``ctx.tenant_id`` an :class:`AuthorizationError` is raised and
    nothing is persisted or routed (Requirement 8.3). Otherwise a
    ``bridge_messages`` row is persisted through the tenant-scoped connection
    from :func:`~finops_api.db.connection_resolver.resolve_connection` with
    ``originating_firm_id = ctx.tenant_id``, ``sender_id = ctx.user_id``, and the
    ``message_body``/``associated_entity_type``/``associated_entity_id`` copied
    from the payload (Requirement 8.2).

    The row is committed **before** publishing on ``chat:bridge:<tenant_id>``
    (Requirement 11.5). A publish failure therefore leaves the already-committed
    row intact and is never rolled back (Requirement 8.5); the publish error
    propagates to the caller after the durable record is safe.

    Args:
        registry: The engine registry used to resolve the tenant connection.
        catalog: The ``Global_Catalog`` engine the resolver reads routing from.
        fanout: The cross-instance pub/sub adapter.
        ctx: The authenticated tenant context (the source of the acting identity).
        envelope: The validated ``bridge``-scoped envelope.

    Raises:
        AuthorizationError: If ``routing.tenant_id != ctx.tenant_id``.
    """
    routing_tenant_id = envelope.routing.get("tenant_id")
    if routing_tenant_id != ctx.tenant_id:
        raise AuthorizationError("bridge tenant boundary violation")

    payload = envelope.payload
    message_body = payload.get("message_body")
    associated_entity_type = payload.get("associated_entity_type")
    associated_entity_id = payload.get("associated_entity_id")

    # Persist the durable record first, on the tenant-scoped connection, and
    # commit before any fan-out so a later publish failure cannot undo it.
    async with resolve_connection(registry, catalog, ctx) as conn:
        await conn.execute(
            insert(bridge_messages).values(
                originating_firm_id=ctx.tenant_id,
                sender_id=ctx.user_id,
                message_body=message_body,
                associated_entity_type=associated_entity_type,
                associated_entity_id=associated_entity_id,
            )
        )
        await conn.commit()

    message = {
        "scope": BRIDGE_SCOPE,
        "action": envelope.action,
        "tenant_id": ctx.tenant_id,
        "sender_id": ctx.user_id,
        "message_body": message_body,
        "associated_entity_type": associated_entity_type,
        "associated_entity_id": associated_entity_id,
    }

    # The row is already durable; a publish failure here must not roll it back.
    await fanout.publish(bridge_topic(ctx.tenant_id), message)


async def handle_dm(
    registry: EngineRegistry,
    catalog: AsyncEngine,
    fanout: RedisFanout,
    manager: ConnectionManager,
    ctx: TenantContext,
    envelope: ChatEnvelope,
) -> None:
    """Persist then fan out and locally deliver a ``dm``-scoped message.

    Rejects the envelope with a :class:`ValidationError` when
    ``payload.encrypted_payload`` is missing or empty, before any side effect
    (Requirement 10.4). Otherwise it derives the deterministic ``Channel_Key``
    from ``ctx.user_id`` and ``routing.recipient_user_id`` and persists an
    ``internal_dms`` row on the ``Global_Catalog`` engine with the ciphertext
    stored **verbatim** — the server never decrypts, re-encrypts, transforms, or
    logs the plaintext (Requirements 10.1, 10.2, 10.3).

    The row is committed **before** the message is published on the
    ``Channel_Key`` topic and delivered to any locally held subscriber
    (Requirement 11.5).

    Args:
        registry: The engine registry supplying the ``Global_Catalog`` engine.
        catalog: The ``Global_Catalog`` engine (unused for the global-scoped
            ``internal_dms`` write but accepted for a uniform handler signature).
        fanout: The cross-instance pub/sub adapter.
        manager: The connection manager used for local delivery.
        ctx: The authenticated tenant context (the source of the acting identity).
        envelope: The validated ``dm``-scoped envelope.

    Raises:
        ValidationError: If ``payload.encrypted_payload`` is missing/empty.
    """
    encrypted_payload = envelope.payload.get("encrypted_payload")
    if not isinstance(encrypted_payload, str) or not encrypted_payload:
        raise ValidationError("dm requires non-empty payload.encrypted_payload")

    recipient_user_id = envelope.routing["recipient_user_id"]
    key = channel_key(ctx.user_id, recipient_user_id)

    # ``internal_dms`` lives in the global_catalog schema, so it is written on
    # the catalog engine rather than a tenant-scoped connection. The durable
    # record is committed before any delivery (Requirement 11.5).
    async with registry.global_catalog_engine.connect() as conn:
        await conn.execute(
            insert(internal_dms).values(
                channel_key=key,
                sender_id=ctx.user_id,
                recipient_id=recipient_user_id,
                encrypted_payload=encrypted_payload,
            )
        )
        await conn.commit()

    message = {
        "scope": DM_SCOPE,
        "action": envelope.action,
        "channel_key": key,
        "sender_id": ctx.user_id,
        "recipient_id": recipient_user_id,
        # Ciphertext carried verbatim; never decrypted or transformed.
        "encrypted_payload": encrypted_payload,
    }

    await fanout.publish(key, message)
    await manager.deliver_local(key, message)


# ---------------------------------------------------------------------------
# Dispatch
# ---------------------------------------------------------------------------


async def dispatch(
    registry: EngineRegistry,
    catalog: AsyncEngine,
    fanout: RedisFanout,
    manager: ConnectionManager,
    envelope: ChatEnvelope,
) -> TenantContext:
    """Authenticate, validate, and route a single chat envelope.

    Runs the three gates in order: authentication
    (:func:`authenticate_envelope`), scope/routing validation
    (:func:`_validate_scope_and_routing`), then dispatch to
    :func:`handle_bridge` or :func:`handle_dm`. A rejection at any gate raises a
    :class:`HubError` subclass and leaves no durable record, performs no
    routing, and delivers nothing (Requirements 7.2, 7.4, 7.5, 11.5).

    Args:
        registry: The engine registry for connection resolution.
        catalog: The ``Global_Catalog`` engine.
        fanout: The cross-instance pub/sub adapter.
        manager: The connection manager for local delivery.
        envelope: The parsed, typed chat envelope to route.

    Returns:
        The authenticated :class:`~finops_api.auth.TenantContext` (useful to the
        caller for subscription bookkeeping).

    Raises:
        AuthenticationError: If the bearer token is missing/invalid.
        ValidationError: If the scope/routing/payload is invalid.
        AuthorizationError: If the bridge tenant boundary is violated.
    """
    ctx = authenticate_envelope(envelope)
    _validate_scope_and_routing(envelope)

    if envelope.scope == BRIDGE_SCOPE:
        await handle_bridge(registry, catalog, fanout, ctx, envelope)
    else:
        await handle_dm(registry, catalog, fanout, manager, ctx, envelope)

    return ctx


class RealtimeHub:
    """Binds the registry, catalog, fan-out, and manager for the ``/ws/chat`` flow.

    The hub holds the four collaborators a dispatch needs and exposes the same
    three-gate flow as the module-level functions through instance methods, so
    the perimeter wiring (task 12.2) can drive everything through one object
    while tests may exercise either the methods or the standalone functions.

    Attributes:
        registry: The engine registry for tenant/catalog connection resolution.
        catalog: The ``Global_Catalog`` engine.
        fanout: The cross-instance pub/sub adapter.
        manager: The connection manager tracking locally held sockets.
    """

    def __init__(
        self,
        registry: EngineRegistry,
        catalog: AsyncEngine,
        fanout: RedisFanout,
        manager: ConnectionManager,
    ) -> None:
        self.registry = registry
        self.catalog = catalog
        self.fanout = fanout
        self.manager = manager

    def authenticate_envelope(self, envelope: ChatEnvelope) -> TenantContext:
        """Resolve the acting context from the envelope token.

        Delegates to the module-level :func:`authenticate_envelope`.
        """
        return authenticate_envelope(envelope)

    async def handle_bridge(self, ctx: TenantContext, envelope: ChatEnvelope) -> None:
        """Persist then fan out a ``bridge`` message (see :func:`handle_bridge`)."""
        await handle_bridge(self.registry, self.catalog, self.fanout, ctx, envelope)

    async def handle_dm(self, ctx: TenantContext, envelope: ChatEnvelope) -> None:
        """Persist then deliver a ``dm`` message (see :func:`handle_dm`)."""
        await handle_dm(self.registry, self.catalog, self.fanout, self.manager, ctx, envelope)

    async def dispatch(self, envelope: ChatEnvelope) -> TenantContext:
        """Authenticate, validate, and route an envelope (see :func:`dispatch`)."""
        return await dispatch(self.registry, self.catalog, self.fanout, self.manager, envelope)
