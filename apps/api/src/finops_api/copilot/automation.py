"""The ``Automation_Runner`` — safe asynchronous automation execution (spec 5).

The :class:`AutomationRunner` executes an ``Automation_Definition``'s ordered
``DSPy_Module`` steps **asynchronously** and records exactly one terminal
``Automation_Run`` (design Component 8, Requirements 8.1-8.7). It is the
automation capability's only execution path and it inherits the copilot's
defining posture — **advisory-only with a single mutation gate**: a run may run
its steps and read the owning tenant's data freely, but it can cause a *ledger*
effect **only** by routing a command-mapped action through the single
:class:`~finops_api.copilot.command_gate.CommandGate`.

The lifecycle is split across two methods so the async scheduling is testable
deterministically:

* :meth:`AutomationRunner.trigger` reads the definition through the
  tenant-scoped :class:`~finops_api.copilot.store.AIRecordStore`, creates an
  ``Automation_Run`` (status ``RUNNING``) in the owning tenant's scope, schedules
  :meth:`_execute` asynchronously, and returns the ``run_id`` immediately
  (Req 8.1). The scheduler is injectable and ``await_completion=True`` runs the
  execution synchronously so tests need no background loop.
* :meth:`AutomationRunner._execute` runs the ordered steps, reading tenant data
  **only** through the resolver for the owning tenant (Req 8.6); routes a
  command-mapped action through the ``CommandGate`` under the owning context
  (Req 8.3); and finalizes the run with **exactly one** terminal status
  (Req 8.2):

  - ``BLOCKED`` when the action's required ``Operation_Scope`` is absent — the
    gate denies before submission so **no** command is forwarded and **no**
    ledger write occurs (Req 8.4);
  - ``FAILED`` when a step (or grounding/gate) raises — **no** subsequent
    ``Authorized_Command_Path`` action is submitted (Req 8.5);
  - ``SUCCEEDED`` otherwise.

Monetary amounts carried into a command action cross the gate as exact
``Monetary_String``s; the gate rejects any binary ``float`` before submission so
no monetary value is ever routed through IEEE-754 (Req 8.7, 14.4).

Every collaborator — the grounding builder, the per-run step runner, the store,
and the gate — is injectable so the runner is unit-testable in isolation with
fakes / a deterministic ``Mock_LM`` and without a real database or event loop.
"""

from __future__ import annotations

import asyncio
from collections.abc import Awaitable, Callable
from inspect import isawaitable
from typing import TYPE_CHECKING, Any
from uuid import UUID

from finops_api.auth import TenantContext

from .command_gate import ACTION_SCOPES, CommandGate
from .grounding import GroundingContext, GroundingOptions, build_grounding
from .models import (
    CAPABILITY_AUTOMATION_STEP,
    RUN_STATUS_BLOCKED,
    RUN_STATUS_FAILED,
    RUN_STATUS_SUCCEEDED,
    AutomationDefinition,
    AutomationRun,
    ScopeGatedAction,
)
from .store import AIRecordStore

if TYPE_CHECKING:  # pragma: no cover - typing only
    from sqlalchemy.ext.asyncio import AsyncEngine

    from finops_api.db.config import EngineRegistry

__all__ = [
    "StepRunner",
    "AutomationRunner",
]

#: A grounding-builder callable matching :func:`build_grounding`. Injectable so
#: the runner can be unit-tested with a fake that returns a fixed grounding,
#: while the default reads the owning tenant's data through the resolver only
#: (Req 8.6).
GroundingFn = Callable[..., Awaitable[GroundingContext]]

#: A per-run step runner. Receives the owning context, the definition being
#: executed, and the owning tenant's grounding snapshot; returns (or awaits)
#: the ordered step outputs. The default is a tolerant pass-through so real
#: ``DSPy_Module`` execution under the bound ``LM_Backend`` can be injected
#: (e.g. a ``Mock_LM``-driven runner in tests). A runner that raises models a
#: failing step and drives the run to ``FAILED`` (Req 8.5).
StepRunner = Callable[
    [TenantContext, AutomationDefinition, GroundingContext],
    "Awaitable[Any] | Any",
]

#: A scheduler that runs the supplied ``_execute`` coroutine asynchronously.
#: Injectable so tests can schedule deterministically; the default uses
#: :func:`asyncio.create_task`.
Scheduler = Callable[[Awaitable[AutomationRun]], Any]


def _default_step_runner(
    ctx: TenantContext,
    definition: AutomationDefinition,
    grounding: GroundingContext,
) -> list[Any]:
    """Tolerant default step runner: pass the ordered step descriptors through.

    Step execution is intentionally tolerant here — the run's key invariants are
    its terminal status, gate routing, tenant isolation, and exact-decimal money,
    not the internal shape of a ``DSPy_Module`` step. Real module execution under
    the bound ``LM_Backend`` (or a ``Mock_LM`` in tests) is injected via the
    ``step_runner`` constructor argument. This default never raises for a
    well-formed definition, so a run with no failing step and no command-mapped
    action completes ``SUCCEEDED``.

    Args:
        ctx: The owning tenant context.
        definition: The definition being executed.
        grounding: The owning tenant's grounding snapshot.

    Returns:
        The definition's ordered step descriptors, unchanged.
    """
    return list(definition.steps or [])


class AutomationRunner:
    """Executes an ``Automation_Definition`` asynchronously to a terminal run.

    All collaborators are injectable so the runner is unit-testable in isolation:
    ``grounding_fn`` (defaults to :func:`build_grounding`, reading only through
    the resolver for the owning tenant), ``step_runner`` (defaults to a tolerant
    pass-through), ``store``, ``gate``, and ``scheduler`` (defaults to
    :func:`asyncio.create_task`).

    Attributes:
        registry: The engine registry passed to the grounding builder.
        catalog: The ``Global_Catalog`` engine passed to the grounding builder.
        store: The tenant-scoped :class:`AIRecordStore` used to read the
            definition and create / finalize the ``Automation_Run``.
        gate: The single :class:`CommandGate` every command-mapped step is routed
            through under the owning context.
    """

    def __init__(
        self,
        registry: EngineRegistry,
        catalog: AsyncEngine,
        *,
        store: AIRecordStore,
        gate: CommandGate,
        grounding_fn: GroundingFn = build_grounding,
        step_runner: StepRunner = _default_step_runner,
        grounding_options: GroundingOptions | None = None,
        scheduler: Scheduler | None = None,
    ) -> None:
        self.registry = registry
        self.catalog = catalog
        self.store = store
        self.gate = gate
        self._grounding_fn = grounding_fn
        self._step_runner = step_runner
        self._grounding_options = grounding_options
        self._scheduler = scheduler
        # Hold strong references to scheduled tasks so they are not garbage
        # collected mid-flight when the default scheduler is used.
        self._tasks: set[asyncio.Task[AutomationRun]] = set()

    async def trigger(
        self,
        ctx: TenantContext,
        definition_id: UUID,
        *,
        await_completion: bool = False,
    ) -> UUID:
        """Create a run and schedule the definition's steps asynchronously.

        Reads the ``Automation_Definition`` through the tenant-scoped store,
        creates an ``Automation_Run`` (status ``RUNNING``) in the owning tenant's
        scope, and schedules :meth:`_execute` to run the ordered steps
        asynchronously, returning the new ``run_id`` immediately (Req 8.1).

        Scheduling is deterministic for tests: with ``await_completion=True`` the
        execution runs to its terminal status before returning; otherwise the
        injected ``scheduler`` (default :func:`asyncio.create_task`) runs it in
        the background.

        Args:
            ctx: The owning tenant context (validated by the ``Auth_Guard``); all
                reads and any command submission use this context only (Req 8.6).
            definition_id: The id of the definition to execute.
            await_completion: When ``True``, await :meth:`_execute` before
                returning so callers/tests observe the finalized run; when
                ``False`` (default), schedule it asynchronously.

        Returns:
            The id of the created ``Automation_Run``.

        Raises:
            KeyError: If no definition with ``definition_id`` exists in the
                owning tenant's scope.
        """
        definition = await self.store.read_automation(ctx, definition_id)
        run = await self.store.create_run(ctx, definition_id)

        coro = self._execute(ctx, definition, run.id)
        if await_completion:
            await coro
        else:
            self._schedule(coro)
        return run.id

    async def _execute(
        self,
        ctx: TenantContext,
        definition: AutomationDefinition,
        run_id: UUID,
    ) -> AutomationRun:
        """Run the ordered steps and finalize the run with one terminal status.

        Builds the owning tenant's grounding through the resolver (Req 8.6), runs
        the ordered ``DSPy_Module`` steps, and — only if every step succeeds —
        routes a command-mapped action through the :class:`CommandGate` under the
        owning context (Req 8.3). The run is finalized with **exactly one**
        terminal status (Req 8.2):

        * ``FAILED`` if grounding or any step raises, or the gate submission
          raises — **no** subsequent command is submitted (Req 8.5);
        * ``BLOCKED`` if the action's required ``Operation_Scope`` is absent —
          the gate denies before submission so **no** command is forwarded and
          **no** ledger write occurs (Req 8.4);
        * ``SUCCEEDED`` otherwise (with ``submitted_action_ref`` set to the
          submission's audit id when a command was forwarded).

        Args:
            ctx: The owning tenant context; the acting identity / scopes for any
                submission derive solely from here (Req 8.6, 9.6).
            definition: The definition whose ordered steps are executed.
            run_id: The id of the ``RUNNING`` run to finalize.

        Returns:
            The finalized :class:`AutomationRun` carrying its terminal status.
        """
        # Phase 1 — read tenant data through the resolver for the owning tenant
        # only (Req 8.6) and run the ordered steps. A grounding or step error
        # finalizes the run FAILED with no command submission (Req 8.5).
        try:
            grounding = await self._build_grounding(ctx)
            await self._run_steps(ctx, definition, grounding)
        except Exception:  # noqa: BLE001 - any step/grounding error ⇒ FAILED (Req 8.5).
            return await self.store.finalize_run(ctx, run_id, RUN_STATUS_FAILED)

        # Phase 2 — only a command-mapped action reaches the ledger, and only via
        # the gate. A definition whose action maps to no command succeeds with no
        # submission.
        action = self._build_action(definition)
        if action is None:
            return await self.store.finalize_run(ctx, run_id, RUN_STATUS_SUCCEEDED)

        # Route the command-mapped step through the single mutation gate under the
        # owning context (Req 8.3). The gate scope-checks, audits, and forwards;
        # a gate/audit failure finalizes the run FAILED with no successful
        # submission (Req 8.5).
        try:
            result = await self.gate.submit(
                ctx, action, capability=CAPABILITY_AUTOMATION_STEP
            )
        except Exception:  # noqa: BLE001 - a gate/audit failure ⇒ FAILED (Req 8.5).
            return await self.store.finalize_run(ctx, run_id, RUN_STATUS_FAILED)

        # A missing required scope ⇒ BLOCKED with no submission and no ledger
        # write (Req 8.4). The gate already submitted nothing in this case.
        if result.authorization_denied:
            return await self.store.finalize_run(ctx, run_id, RUN_STATUS_BLOCKED)

        # The action was forwarded under the owning context: SUCCEEDED, recording
        # the submission's audit id as the run's action reference.
        return await self.store.finalize_run(
            ctx,
            run_id,
            RUN_STATUS_SUCCEEDED,
            submitted_action_ref=result.audit_id,
        )

    # -- Internal helpers ---------------------------------------------------

    async def _build_grounding(self, ctx: TenantContext) -> GroundingContext:
        """Assemble the owning tenant's grounding through the resolver (Req 8.6).

        Reads tenant data only via the resolver for ``ctx`` so a run never
        touches another tenant's storage. Supports a sync or async injected
        grounding function.

        Args:
            ctx: The owning tenant context.

        Returns:
            The owning tenant's :class:`GroundingContext`.
        """
        maybe = self._grounding_fn(
            self.registry, self.catalog, ctx, options=self._grounding_options
        )
        if isawaitable(maybe):
            return await maybe
        return maybe

    async def _run_steps(
        self,
        ctx: TenantContext,
        definition: AutomationDefinition,
        grounding: GroundingContext,
    ) -> Any:
        """Run the definition's ordered steps via the injected step runner.

        Supports a sync or async step runner. Any exception the runner raises
        propagates to :meth:`_execute`, which finalizes the run ``FAILED``
        (Req 8.5).

        Args:
            ctx: The owning tenant context.
            definition: The definition being executed.
            grounding: The owning tenant's grounding snapshot.

        Returns:
            The ordered step outputs produced by the runner.
        """
        outcome = self._step_runner(ctx, definition, grounding)
        if isawaitable(outcome):
            return await outcome
        return outcome

    @staticmethod
    def _build_action(definition: AutomationDefinition) -> ScopeGatedAction | None:
        """Build the command-mapped action for a definition, if any (Req 8.3).

        The terminal ``action`` maps to an ``Authorized_Command_Path`` command
        when its ``"name"`` is a key of
        :data:`~finops_api.copilot.command_gate.ACTION_SCOPES`. When it does, a
        :class:`ScopeGatedAction` is constructed from the action's ``payload``
        (monetary fields carried verbatim as ``Monetary_String``s — Req 8.7),
        ``aggregate_id`` (defaulting to the definition id), and
        ``expected_version``. When the action maps to no command, ``None`` is
        returned and the run succeeds without any submission.

        Args:
            definition: The definition whose terminal action is inspected.

        Returns:
            The :class:`ScopeGatedAction` to route through the gate, or ``None``
            when the action maps to no command.
        """
        action = definition.action or {}
        name = action.get("name")
        if not isinstance(name, str) or name not in ACTION_SCOPES:
            return None

        payload = action.get("payload")
        payload = dict(payload) if isinstance(payload, dict) else {}

        aggregate_id = action.get("aggregate_id")
        if aggregate_id is None:
            aggregate_id = str(definition.id)
        expected_version = int(action.get("expected_version", 0))

        return ScopeGatedAction(
            name=name,
            payload=payload,
            aggregate_id=str(aggregate_id),
            expected_version=expected_version,
        )

    def _schedule(self, coro: Awaitable[AutomationRun]) -> Any:
        """Schedule ``_execute`` to run asynchronously.

        Uses the injected scheduler when supplied; otherwise schedules the
        coroutine with :func:`asyncio.create_task`, holding a strong reference to
        the task until it completes so it is not garbage collected mid-flight.

        Args:
            coro: The :meth:`_execute` coroutine to run in the background.

        Returns:
            The injected scheduler's return value, or the created
            :class:`asyncio.Task`.
        """
        if self._scheduler is not None:
            return self._scheduler(coro)
        task: asyncio.Task[AutomationRun] = asyncio.create_task(coro)
        self._tasks.add(task)
        task.add_done_callback(self._tasks.discard)
        return task
