import { useState } from "react";
import { useTranslation } from "react-i18next";
import { Shield, Plus, UserPlus, X } from "lucide-react";
import { useAuthStore } from "@/lib/stores/auth-store";
import { useMembers, useRoles, usePermissions, useCreateRole, useDeleteRole } from "@/lib/hooks/useApi";
import type { Permission } from "@/types";

type Tab = "members" | "roles";

export function AccessPage() {
  const { t } = useTranslation();
  const { organisation } = useAuthStore();
  const orgId = organisation?.id || "";
  const { data: members = [] } = useMembers(orgId || undefined);
  const { data: roles = [] } = useRoles(orgId || undefined);
  const { data: permissions = [] } = usePermissions(orgId || undefined);
  const createRole = useCreateRole(orgId);
  const deleteRole = useDeleteRole(orgId);
  const [tab, setTab] = useState<Tab>("members");
  const [showRoleModal, setShowRoleModal] = useState(false);
  const [roleName, setRoleName] = useState("");
  const [roleDesc, setRoleDesc] = useState("");
  const [selectedPerms, setSelectedPerms] = useState<Set<string>>(new Set());

  const permsByModule = permissions.reduce<Record<string, Permission[]>>((acc, p) => {
    if (!acc[p.module]) acc[p.module] = [];
    acc[p.module].push(p);
    return acc;
  }, {});

  async function handleCreateRole(e: React.FormEvent) {
    e.preventDefault();
    await createRole.mutateAsync({ name: roleName, description: roleDesc, permission_ids: Array.from(selectedPerms) });
    setShowRoleModal(false);
    setRoleName("");
    setRoleDesc("");
    setSelectedPerms(new Set());
  }

  function togglePerm(permId: string) {
    setSelectedPerms((prev) => {
      const next = new Set(prev);
      if (next.has(permId)) next.delete(permId);
      else next.add(permId);
      return next;
    });
  }

  return (
    <div className="space-y-6">
      <div className="flex items-center gap-3">
        <Shield className="h-7 w-7 text-ledger-green" />
        <h1 className="text-2xl font-bold text-gray-900">{t("access_title")}</h1>
      </div>

      {/* Tabs */}
      <div className="flex gap-1 rounded-lg border border-gray-200 bg-gray-50 p-1 w-fit">
        {(["members", "roles"] as Tab[]).map((tabKey) => (
          <button
            type="button"
            key={tabKey}
            onClick={() => setTab(tabKey)}
            className={`rounded-md px-4 py-1.5 text-sm font-medium transition-colors ${
              tab === tabKey ? "bg-white text-gray-900 shadow-sm" : "text-gray-500 hover:text-gray-700"
            }`}
          >
            {t(tabKey === "members" ? "access_members" : "access_roles")}
          </button>
        ))}
      </div>

      {tab === "members" && (
        <div className="rounded-xl border border-gray-200 bg-white shadow-sm">
          <div className="flex items-center justify-between border-b border-gray-200 px-6 py-4">
            <h2 className="text-lg font-semibold text-gray-900">{t("access_members")}</h2>
            <button type="button" className="flex items-center gap-2 rounded-lg bg-ledger-green px-4 py-2 text-sm font-medium text-white hover:bg-ledger-green/90">
              <UserPlus className="h-4 w-4" /> {t("access_invite")}
            </button>
          </div>
          <div className="divide-y divide-gray-50">
            {members.map((member) => (
              <div key={member.id} className="flex items-center justify-between px-6 py-4">
                <div>
                  <p className="font-medium text-gray-900">{member.full_name || member.email}</p>
                  <p className="text-sm text-gray-500">
                    {member.email}
                    {member.phone ? ` · ${member.phone}` : ""}
                  </p>
                </div>
                <div className="flex flex-wrap gap-1">
                  {member.permissions.slice(0, 3).map((p) => (
                    <span key={p} className="rounded-full bg-ledger-green/10 px-2 py-0.5 text-xs text-ledger-green">
                      {p}
                    </span>
                  ))}
                  {member.permissions.length > 3 && (
                    <span className="rounded-full bg-gray-100 px-2 py-0.5 text-xs text-gray-500">
                      +{member.permissions.length - 3}
                    </span>
                  )}
                </div>
              </div>
            ))}
            {members.length === 0 && (
              <p className="px-6 py-8 text-center text-sm text-gray-400">No members yet.</p>
            )}
          </div>
        </div>
      )}

      {tab === "roles" && (
        <div className="space-y-4">
          <div className="flex justify-end">
            <button
              type="button"
              onClick={() => setShowRoleModal(true)}
              className="flex items-center gap-2 rounded-lg bg-ledger-green px-4 py-2 text-sm font-medium text-white hover:bg-ledger-green/90"
            >
              <Plus className="h-4 w-4" /> {t("access_create_role")}
            </button>
          </div>
          <div className="grid gap-4 md:grid-cols-2 lg:grid-cols-3">
            {roles.map((role) => (
              <div key={role.id} className="rounded-xl border border-gray-200 bg-white p-5 shadow-sm">
                <div className="flex items-start justify-between">
                  <div>
                    <h3 className="font-semibold text-gray-900">{role.name}</h3>
                    <span
                      className={`mt-1 inline-block rounded-full px-2 py-0.5 text-xs ${
                        role.is_system ? "bg-blue-50 text-blue-700" : "bg-purple-50 text-purple-700"
                      }`}
                    >
                      {role.is_system ? t("access_system_role") : t("access_custom_role")}
                    </span>
                  </div>
                  {!role.is_system && (
                    <button
                      type="button"
                      aria-label="Delete role"
                      title="Delete role"
                      onClick={() => {
                        if (window.confirm("Are you sure you want to delete this role?")) {
                          deleteRole.mutate(role.id);
                        }
                      }}
                      className="rounded p-1 text-gray-400 hover:bg-red-50 hover:text-red-500 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-red-500"
                    >
                      <X className="h-4 w-4" />
                    </button>
                  )}
                </div>
                <p className="mt-1 text-sm text-gray-500">{role.description}</p>
                <div className="mt-3 flex flex-wrap gap-1">
                  {role.permissions.slice(0, 5).map((p) => (
                    <span key={p} className="rounded-full bg-gray-100 px-2 py-0.5 text-xs text-gray-600">
                      {p}
                    </span>
                  ))}
                  {role.permissions.length > 5 && (
                    <span className="rounded-full bg-gray-100 px-2 py-0.5 text-xs text-gray-500">
                      +{role.permissions.length - 5}
                    </span>
                  )}
                </div>
              </div>
            ))}
          </div>
        </div>
      )}

      {/* Role Create Modal */}
      {showRoleModal && (
        <div className="fixed inset-0 z-50 flex items-start justify-center overflow-y-auto bg-black/50 py-8">
          <div className="w-full max-w-2xl rounded-xl bg-white p-6 shadow-xl">
            <div className="mb-4 flex items-center justify-between">
              <h3 className="text-lg font-semibold text-gray-900">{t("access_create_role")}</h3>
              <button
                type="button"
                onClick={() => setShowRoleModal(false)}
                aria-label="Close modal"
                title="Close"
                className="rounded p-1 text-gray-400 hover:text-gray-600 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-gray-300"
              >
                <X className="h-5 w-5" />
              </button>
            </div>
            <form onSubmit={handleCreateRole} className="space-y-4">
              <div>
                <label className="mb-1 block text-sm font-medium text-gray-700">{t("access_role_name")}</label>
                <input
                  value={roleName}
                  onChange={(e) => setRoleName(e.target.value)}
                  required
                  className="w-full rounded-lg border border-gray-300 px-3 py-2 text-sm"
                />
              </div>
              <div>
                <label className="mb-1 block text-sm font-medium text-gray-700">{t("access_role_description")}</label>
                <input
                  value={roleDesc}
                  onChange={(e) => setRoleDesc(e.target.value)}
                  className="w-full rounded-lg border border-gray-300 px-3 py-2 text-sm"
                />
              </div>
              <div>
                <label className="mb-2 block text-sm font-medium text-gray-700">{t("access_select_permissions")}</label>
                <div className="max-h-64 overflow-y-auto rounded-lg border border-gray-200 p-3 space-y-4">
                  {Object.entries(permsByModule).map(([module, perms]) => (
                    <div key={module}>
                      <p className="mb-2 text-xs font-semibold uppercase tracking-wide text-gray-500">{module}</p>
                      <div className="grid grid-cols-2 gap-1">
                        {perms.map((perm) => (
                          <label
                            key={perm.id}
                            className="flex cursor-pointer items-center gap-2 rounded p-1.5 hover:bg-gray-50"
                          >
                            <input
                              type="checkbox"
                              checked={selectedPerms.has(perm.id)}
                              onChange={() => togglePerm(perm.id)}
                              className="h-4 w-4 rounded border-gray-300 text-ledger-green"
                            />
                            <span className="text-sm text-gray-700">{perm.action}</span>
                          </label>
                        ))}
                      </div>
                    </div>
                  ))}
                </div>
              </div>
              <div className="flex gap-3">
                <button
                  type="submit"
                  disabled={createRole.isPending}
                  className="flex-1 rounded-lg bg-ledger-green py-2 text-sm font-medium text-white hover:bg-ledger-green/90 disabled:opacity-50"
                >
                  {t("common_create")}
                </button>
                <button
                  type="button"
                  onClick={() => setShowRoleModal(false)}
                  className="flex-1 rounded-lg border border-gray-300 py-2 text-sm text-gray-700 hover:bg-gray-50"
                >
                  {t("common_cancel")}
                </button>
              </div>
            </form>
          </div>
        </div>
      )}
    </div>
  );
}
