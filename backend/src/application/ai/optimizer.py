"""DSPy prompt optimizer for LedgerMind Copilot."""
from __future__ import annotations

import json
from uuid import uuid4

from application.ai.signatures import DSPY_AVAILABLE

if DSPY_AVAILABLE:
    import dspy

from sqlalchemy import select


class CopilotOptimizer:
    """Wraps dspy.BootstrapFewShot / MIPROv2 and persists compiled programs to DB."""

    def __init__(self, db, optimizer_type: str = 'BootstrapFewShot') -> None:
        self._db = db
        self._optimizer_type = optimizer_type

    async def load_compiled_program(self, module_name: str) -> dict | None:
        from infrastructure.database.models.tax_models import AICompiledProgramModel
        async with self._db.session() as session:
            result = await session.execute(
                select(AICompiledProgramModel)
                .where(
                    AICompiledProgramModel.module_name == module_name,
                    AICompiledProgramModel.is_active == True,
                )
                .order_by(AICompiledProgramModel.created_at.desc())
                .limit(1)
            )
            row = result.scalar_one_or_none()
            return row.compiled_json if row else None

    async def save_compiled_program(self, module_name: str, compiled_json: dict) -> None:
        from datetime import UTC, datetime
        from infrastructure.database.models.tax_models import AICompiledProgramModel
        async with self._db.session() as session:
            # Deactivate existing active programs for this module
            existing = await session.execute(
                select(AICompiledProgramModel).where(
                    AICompiledProgramModel.module_name == module_name,
                    AICompiledProgramModel.is_active == True,
                )
            )
            for row in existing.scalars().all():
                row.is_active = False
            new_program = AICompiledProgramModel(
                id=str(uuid4()),
                module_name=module_name,
                compiled_json=compiled_json,
                is_active=True,
            )
            session.add(new_program)
            await session.commit()

    async def load_training_examples(self, module_name: str) -> list:
        from infrastructure.database.models.tax_models import AITrainingExampleModel
        async with self._db.session() as session:
            result = await session.execute(
                select(AITrainingExampleModel)
                .where(AITrainingExampleModel.module_name == module_name)
                .order_by(AITrainingExampleModel.quality_score.desc())
                .limit(50)
            )
            rows = result.scalars().all()
            if not DSPY_AVAILABLE:
                return []
            return [
                dspy.Example(**row.inputs_json, **row.outputs_json).with_inputs(*list(row.inputs_json.keys()))
                for row in rows
            ]
