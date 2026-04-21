from __future__ import annotations

from datetime import UTC, datetime

from sqlalchemy import Boolean, DateTime, ForeignKey, String, Text, UniqueConstraint
from sqlalchemy.orm import Mapped, mapped_column

from infrastructure.database.base import Base


class PermissionModel(Base):
    __tablename__ = 'permissions'

    id: Mapped[str] = mapped_column(String(36), primary_key=True)
    module: Mapped[str] = mapped_column(String(64))
    action: Mapped[str] = mapped_column(String(64))
    description: Mapped[str] = mapped_column(Text(), default='')
    __table_args__ = (UniqueConstraint('module', 'action', name='uq_permission_module_action'),)


class RolePresetModel(Base):
    __tablename__ = 'role_presets'

    id: Mapped[str] = mapped_column(String(36), primary_key=True)
    org_id: Mapped[str | None] = mapped_column(ForeignKey('organisations.id'), nullable=True, index=True)
    name: Mapped[str] = mapped_column(String(128))
    description: Mapped[str] = mapped_column(Text(), default='')
    is_system: Mapped[bool] = mapped_column(Boolean, default=False)
    created_at: Mapped[datetime] = mapped_column(DateTime(timezone=True), default=lambda: datetime.now(UTC))


class RolePresetPermissionModel(Base):
    __tablename__ = 'role_preset_permissions'

    id: Mapped[str] = mapped_column(String(36), primary_key=True)
    preset_id: Mapped[str] = mapped_column(ForeignKey('role_presets.id'), index=True)
    permission_id: Mapped[str] = mapped_column(ForeignKey('permissions.id'), index=True)
    __table_args__ = (UniqueConstraint('preset_id', 'permission_id', name='uq_preset_permission'),)


class UserRoleAssignmentModel(Base):
    __tablename__ = 'user_role_assignments'

    id: Mapped[str] = mapped_column(String(36), primary_key=True)
    user_id: Mapped[str] = mapped_column(ForeignKey('users.id'), index=True)
    org_id: Mapped[str] = mapped_column(ForeignKey('organisations.id'), index=True)
    entity_id: Mapped[str | None] = mapped_column(ForeignKey('legal_entities.id'), nullable=True, index=True)
    preset_id: Mapped[str] = mapped_column(ForeignKey('role_presets.id'), index=True)
    granted_by: Mapped[str | None] = mapped_column(String(36), nullable=True)
    granted_at: Mapped[datetime] = mapped_column(DateTime(timezone=True), default=lambda: datetime.now(UTC))
