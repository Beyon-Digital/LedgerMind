from __future__ import annotations

from datetime import UTC, datetime
from uuid import uuid4

from sqlalchemy import delete, select

from application.permissions import PERMISSION_MANIFEST, ROLE_PRESET_PERMISSIONS
from infrastructure.database.models.rbac_models import (
    PermissionModel,
    RolePresetModel,
    RolePresetPermissionModel,
    UserRoleAssignmentModel,
)


class RbacService:
    def __init__(self, db) -> None:
        self._db = db

    async def seed_permissions_and_presets(self) -> None:
        """Called at startup to ensure DB has all permissions and system role presets."""
        async with self._db.session() as session:
            # Seed permissions
            for module, action, description in PERMISSION_MANIFEST:
                existing = await session.execute(
                    select(PermissionModel).where(
                        PermissionModel.module == module,
                        PermissionModel.action == action,
                    )
                )
                if not existing.scalar_one_or_none():
                    session.add(PermissionModel(id=str(uuid4()), module=module, action=action, description=description))
            await session.flush()

            # Seed system role presets
            for preset_name, perm_list in ROLE_PRESET_PERMISSIONS.items():
                existing_preset = await session.execute(
                    select(RolePresetModel).where(
                        RolePresetModel.name == preset_name,
                        RolePresetModel.is_system == True,
                    )
                )
                preset = existing_preset.scalar_one_or_none()
                if not preset:
                    preset = RolePresetModel(
                        id=str(uuid4()),
                        name=preset_name,
                        is_system=True,
                        description=f"System role: {preset_name}",
                    )
                    session.add(preset)
                    await session.flush()
                # Ensure all permissions are linked
                for module, action in perm_list:
                    perm = await session.execute(
                        select(PermissionModel).where(
                            PermissionModel.module == module,
                            PermissionModel.action == action,
                        )
                    )
                    perm = perm.scalar_one_or_none()
                    if perm:
                        existing_link = await session.execute(
                            select(RolePresetPermissionModel).where(
                                RolePresetPermissionModel.preset_id == preset.id,
                                RolePresetPermissionModel.permission_id == perm.id,
                            )
                        )
                        if not existing_link.scalar_one_or_none():
                            session.add(RolePresetPermissionModel(
                                id=str(uuid4()),
                                preset_id=preset.id,
                                permission_id=perm.id,
                            ))
            await session.commit()

    async def list_permissions(self) -> list[dict]:
        async with self._db.session() as session:
            result = await session.execute(
                select(PermissionModel).order_by(PermissionModel.module, PermissionModel.action)
            )
            return [
                {
                    "id": p.id,
                    "module": p.module,
                    "action": p.action,
                    "key": f"{p.module}:{p.action}",
                    "description": p.description,
                }
                for p in result.scalars().all()
            ]

    async def list_role_presets(self, org_id: str) -> list[dict]:
        async with self._db.session() as session:
            result = await session.execute(
                select(RolePresetModel).where(
                    (RolePresetModel.is_system == True) | (RolePresetModel.org_id == org_id)
                ).order_by(RolePresetModel.is_system.desc(), RolePresetModel.name)
            )
            presets = result.scalars().all()
            out = []
            for preset in presets:
                perm_result = await session.execute(
                    select(PermissionModel).join(
                        RolePresetPermissionModel,
                        RolePresetPermissionModel.permission_id == PermissionModel.id,
                    ).where(RolePresetPermissionModel.preset_id == preset.id)
                )
                perms = perm_result.scalars().all()
                out.append({
                    "id": preset.id,
                    "name": preset.name,
                    "description": preset.description,
                    "is_system": preset.is_system,
                    "org_id": preset.org_id,
                    "permissions": [f"{p.module}:{p.action}" for p in perms],
                })
            return out

    async def create_role_preset(self, org_id: str, *, name: str, description: str, permission_ids: list[str]) -> dict:
        async with self._db.session() as session:
            preset = RolePresetModel(
                id=str(uuid4()),
                org_id=org_id,
                name=name,
                description=description,
                is_system=False,
            )
            session.add(preset)
            await session.flush()
            for pid in permission_ids:
                session.add(RolePresetPermissionModel(id=str(uuid4()), preset_id=preset.id, permission_id=pid))
            await session.commit()
            return {"id": preset.id, "name": preset.name, "is_system": False}

    async def update_role_preset(self, preset_id: str, org_id: str, *, name: str | None = None, description: str | None = None, permission_ids: list[str] | None = None) -> dict:
        async with self._db.session() as session:
            preset = await session.get(RolePresetModel, preset_id)
            if not preset or preset.is_system or preset.org_id != org_id:
                raise ValueError("Cannot update this role preset")
            if name:
                preset.name = name
            if description is not None:
                preset.description = description
            if permission_ids is not None:
                await session.execute(
                    delete(RolePresetPermissionModel).where(RolePresetPermissionModel.preset_id == preset_id)
                )
                for pid in permission_ids:
                    session.add(RolePresetPermissionModel(id=str(uuid4()), preset_id=preset_id, permission_id=pid))
            await session.commit()
            return {"id": preset.id, "name": preset.name}

    async def delete_role_preset(self, preset_id: str, org_id: str) -> None:
        async with self._db.session() as session:
            preset = await session.get(RolePresetModel, preset_id)
            if not preset or preset.is_system or preset.org_id != org_id:
                raise ValueError("Cannot delete this role preset")
            await session.execute(
                delete(RolePresetPermissionModel).where(RolePresetPermissionModel.preset_id == preset_id)
            )
            await session.delete(preset)
            await session.commit()

    async def get_user_permissions(self, user_id: str, org_id: str) -> set[str]:
        """Returns set of 'module:action' strings for a user in an org."""
        async with self._db.session() as session:
            assignments = await session.execute(
                select(UserRoleAssignmentModel).where(
                    UserRoleAssignmentModel.user_id == user_id,
                    UserRoleAssignmentModel.org_id == org_id,
                )
            )
            assignments = assignments.scalars().all()
            permissions: set[str] = set()
            for assignment in assignments:
                perms = await session.execute(
                    select(PermissionModel).join(
                        RolePresetPermissionModel,
                        RolePresetPermissionModel.permission_id == PermissionModel.id,
                    ).where(RolePresetPermissionModel.preset_id == assignment.preset_id)
                )
                for perm in perms.scalars().all():
                    permissions.add(f"{perm.module}:{perm.action}")
            return permissions

    async def assign_role(self, *, user_id: str, org_id: str, preset_id: str, entity_id: str | None = None, granted_by: str) -> None:
        async with self._db.session() as session:
            assignment = UserRoleAssignmentModel(
                id=str(uuid4()),
                user_id=user_id,
                org_id=org_id,
                entity_id=entity_id,
                preset_id=preset_id,
                granted_by=granted_by,
            )
            session.add(assignment)
            await session.commit()

    async def list_members(self, org_id: str) -> list[dict]:
        from infrastructure.database.models.auth_models import UserModel
        from infrastructure.database.models.membership_models import OrganisationMembershipModel

        async with self._db.session() as session:
            memberships = await session.execute(
                select(OrganisationMembershipModel).where(
                    OrganisationMembershipModel.org_id == org_id,
                    OrganisationMembershipModel.status == "active",
                )
            )
            memberships = memberships.scalars().all()
            members = []
            for m in memberships:
                user = await session.get(UserModel, m.user_id)
                if not user:
                    continue
                user_perms = await self.get_user_permissions(user.id, org_id)
                members.append({
                    "id": user.id,
                    "email": user.email,
                    "full_name": user.full_name,
                    "phone": getattr(user, "phone", None),
                    "permissions": list(user_perms),
                    "joined_at": m.accepted_at.isoformat() if m.accepted_at else None,
                })
            return members
