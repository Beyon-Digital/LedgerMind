"""Typed ``ChatEnvelope`` for the realtime ``/ws/chat`` perimeter.

This module promotes the scaffold's loosely-typed JSON envelope (validated
inline by ``ws_chat.route_chat_envelope``) into a validated, immutable
``ChatEnvelope`` structure carrying the five PRD §3.3 fields: ``action``,
``scope`` (``"bridge"`` or ``"dm"``), ``authentication_token`` (the JWT bearer
token), ``routing`` (a mapping — ``tenant_id`` for bridge, ``recipient_user_id``
for dm), and ``payload`` (a mapping — ``message_body`` /
``associated_entity_type`` / ``associated_entity_id`` for bridge,
``encrypted_payload`` for dm).

The scope/routing validation *constants* are reused verbatim from
``ws_chat`` (:data:`~finops_api.ws_chat.BRIDGE_SCOPE`,
:data:`~finops_api.ws_chat.DM_SCOPE`, and the module-level ``_SCOPE_ROUTING_KEY``
table re-exposed here as :data:`SCOPE_ROUTING_KEY`) so the typed model and the
router agree on a single source of truth for the supported scopes and the
routing key each one requires.

This module is intentionally the **typed model only**: :meth:`ChatEnvelope.from_raw`
parses a raw mapping into the typed fields, normalizing ``routing`` and
``payload`` to plain ``dict``s and tolerating a missing/non-mapping shape by
substituting an empty mapping. The authentication, scope/routing rejection, and
side-effecting dispatch logic live in the ``Realtime_Hub`` (task 10.1); the
model deliberately does **not** duplicate them. The convenience accessors
(:attr:`ChatEnvelope.routing_key`, :meth:`ChatEnvelope.routing_value`) merely
expose the scope-required routing key/value for the hub to validate.
"""

from __future__ import annotations

from dataclasses import dataclass, field
from typing import Any

from finops_api.ws_chat import BRIDGE_SCOPE, DM_SCOPE
from finops_api.ws_chat import _SCOPE_ROUTING_KEY as _WS_SCOPE_ROUTING_KEY

__all__ = [
    "BRIDGE_SCOPE",
    "DM_SCOPE",
    "SCOPE_ROUTING_KEY",
    "ChatEnvelope",
]

#: Public re-export of the scaffold's scope → required-routing-key table
#: (``ws_chat._SCOPE_ROUTING_KEY``): ``"bridge"`` requires ``"tenant_id"`` and
#: ``"dm"`` requires ``"recipient_user_id"``. Reused verbatim so the typed model
#: and ``route_chat_envelope`` share one source of truth.
SCOPE_ROUTING_KEY: dict[str, str] = dict(_WS_SCOPE_ROUTING_KEY)


def _as_mapping(value: Any) -> dict[str, Any]:
    """Coerce a raw value into a plain ``dict``, treating non-mappings as empty.

    The hub is responsible for rejecting envelopes whose ``routing``/``payload``
    are absent or malformed; this helper simply guarantees the typed fields are
    always plain ``dict``s so callers never juggle ``None``.
    """
    if isinstance(value, dict):
        return dict(value)
    return {}


@dataclass(frozen=True)
class ChatEnvelope:
    """An immutable, typed realtime chat envelope (PRD §3.3).

    Attributes:
        action: The client-declared action for the envelope (e.g. ``"send"``).
        scope: The routing scope; expected to be :data:`BRIDGE_SCOPE` or
            :data:`DM_SCOPE`. The value is carried as-is; the ``Realtime_Hub``
            rejects unsupported scopes.
        authentication_token: The JWT bearer token the hub decodes through the
            existing ``Auth_Guard`` to resolve the acting ``TenantContext``.
        routing: The routing mapping — ``tenant_id`` for a bridge envelope,
            ``recipient_user_id`` for a dm envelope.
        payload: The message payload — ``message_body`` /
            ``associated_entity_type`` / ``associated_entity_id`` for bridge,
            ``encrypted_payload`` for dm.
    """

    action: str
    scope: str
    authentication_token: str
    routing: dict[str, Any] = field(default_factory=dict)
    payload: dict[str, Any] = field(default_factory=dict)

    @classmethod
    def from_raw(cls, raw: Any) -> ChatEnvelope:
        """Parse a raw decoded JSON mapping into a typed ``ChatEnvelope``.

        Pulls the five PRD §3.3 fields off ``raw``, coercing ``action``,
        ``scope``, and ``authentication_token`` to strings and normalizing
        ``routing``/``payload`` to plain ``dict``s. A missing or non-mapping
        ``routing``/``payload`` becomes an empty mapping; the hub performs the
        actual scope/routing/authentication rejection (this is the typed model
        only).

        Args:
            raw: The decoded JSON message, expected to be a mapping.

        Returns:
            A frozen ``ChatEnvelope`` carrying the parsed fields.

        Raises:
            TypeError: If ``raw`` is not a mapping.
        """
        if not isinstance(raw, dict):
            raise TypeError(f"ChatEnvelope.from_raw expected a mapping, got {type(raw).__name__}")

        return cls(
            action=str(raw.get("action", "")),
            scope=str(raw.get("scope", "")),
            authentication_token=str(raw.get("authentication_token", "")),
            routing=_as_mapping(raw.get("routing")),
            payload=_as_mapping(raw.get("payload")),
        )

    @property
    def routing_key(self) -> str | None:
        """The routing key this envelope's ``scope`` requires, or ``None``.

        Returns ``"tenant_id"`` for a bridge envelope and ``"recipient_user_id"``
        for a dm envelope (per :data:`SCOPE_ROUTING_KEY`); ``None`` when ``scope``
        is unsupported.
        """
        return SCOPE_ROUTING_KEY.get(self.scope)

    def routing_value(self) -> Any | None:
        """The value of the scope-required routing key, or ``None`` if absent.

        Returns ``None`` when ``scope`` is unsupported or the required routing
        key is missing from :attr:`routing`. The hub treats a missing/empty
        value as a validation failure.
        """
        key = self.routing_key
        if key is None:
            return None
        return self.routing.get(key)
