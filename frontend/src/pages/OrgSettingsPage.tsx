import { useState } from "react";
import { useTranslation } from "react-i18next";
import { Building2, Plus, Pencil } from "lucide-react";
import { useAuthStore } from "@/lib/stores/auth-store";
import {
  useOrgs,
  useOrgEntities,
  useUpdateOrg,
  useCreateEntity,
  useCatalogCountries,
  useCatalogCurrencies,
  useCatalogJurisdictions,
  useCatalogLegalForms,
  useCatalogIndustries,
  useCatalogTimezones,
} from "@/lib/hooks/useApi";

export function OrgSettingsPage() {
  const { t } = useTranslation();
  const { organisation } = useAuthStore();
  const orgId = organisation?.id;
  const { data: orgs = [] } = useOrgs();
  const { data: entities = [] } = useOrgEntities(orgId);
  const { data: countries = [] } = useCatalogCountries();
  const { data: currencies = [] } = useCatalogCurrencies();
  const { data: jurisdictions = [] } = useCatalogJurisdictions();
  const { data: legalForms = [] } = useCatalogLegalForms();
  const { data: industries = [] } = useCatalogIndustries();
  const { data: timezones = [] } = useCatalogTimezones();
  const updateOrg = useUpdateOrg();
  const createEntity = useCreateEntity(orgId || "");
  const org = orgs.find((o) => o.id === orgId);

  const [orgForm, setOrgForm] = useState({
    name: org?.name || "",
    country_code: org?.country_code || "US",
    legal_type: org?.legal_type || "",
    industry: org?.industry || "",
    timezone: org?.timezone || "UTC",
  });

  const [showEntityModal, setShowEntityModal] = useState(false);
  const [entityForm, setEntityForm] = useState({
    name: "",
    jurisdiction: "US",
    base_currency: "USD",
    legal_form: "",
    industry: "",
  });

  async function handleSaveOrg(e: React.FormEvent) {
    e.preventDefault();
    if (!orgId) return;
    await updateOrg.mutateAsync({ orgId, data: orgForm });
  }

  async function handleCreateEntity(e: React.FormEvent) {
    e.preventDefault();
    await createEntity.mutateAsync(entityForm);
    setShowEntityModal(false);
  }

  return (
    <div className="space-y-8">
      <div className="flex items-center gap-3">
        <Building2 className="h-7 w-7 text-ledger-green" />
        <h1 className="text-2xl font-bold text-gray-900">{t("org_title")}</h1>
      </div>

      {/* Org Profile */}
      <div className="rounded-xl border border-gray-200 bg-white p-6 shadow-sm">
        <h2 className="mb-6 text-lg font-semibold text-gray-900">{t("org_profile")}</h2>
        <form onSubmit={handleSaveOrg} className="grid gap-4 sm:grid-cols-2">
          <div>
            <label className="mb-1 block text-sm font-medium text-gray-700">{t("common_name")}</label>
            <input
              value={orgForm.name}
              onChange={(e) => setOrgForm((f) => ({ ...f, name: e.target.value }))}
              className="w-full rounded-lg border border-gray-300 px-3 py-2 text-sm"
            />
          </div>
          <div>
            <label className="mb-1 block text-sm font-medium text-gray-700">{t("common_country")}</label>
            <select
              value={orgForm.country_code}
              onChange={(e) => setOrgForm((f) => ({ ...f, country_code: e.target.value }))}
              className="w-full rounded-lg border border-gray-300 px-3 py-2 text-sm"
            >
              {countries.map((c) => (
                <option key={c.code} value={c.code}>
                  {c.name}
                </option>
              ))}
            </select>
          </div>
          <div>
            <label className="mb-1 block text-sm font-medium text-gray-700">{t("common_legal_type")}</label>
            <select
              value={orgForm.legal_type}
              onChange={(e) => setOrgForm((f) => ({ ...f, legal_type: e.target.value }))}
              className="w-full rounded-lg border border-gray-300 px-3 py-2 text-sm"
            >
              <option value="">{t("common_select")}</option>
              {legalForms.map((lf) => (
                <option key={lf.code} value={lf.code}>
                  {lf.name}
                </option>
              ))}
            </select>
          </div>
          <div>
            <label className="mb-1 block text-sm font-medium text-gray-700">{t("common_industry")}</label>
            <select
              value={orgForm.industry}
              onChange={(e) => setOrgForm((f) => ({ ...f, industry: e.target.value }))}
              className="w-full rounded-lg border border-gray-300 px-3 py-2 text-sm"
            >
              <option value="">{t("common_select")}</option>
              {industries.map((ind) => (
                <option key={ind.code} value={ind.code}>
                  {ind.name}
                </option>
              ))}
            </select>
          </div>
          <div>
            <label className="mb-1 block text-sm font-medium text-gray-700">{t("common_timezone")}</label>
            <select
              value={orgForm.timezone}
              onChange={(e) => setOrgForm((f) => ({ ...f, timezone: e.target.value }))}
              className="w-full rounded-lg border border-gray-300 px-3 py-2 text-sm"
            >
              {timezones.map((tz) => (
                <option key={tz.id} value={tz.id}>
                  {tz.name}
                </option>
              ))}
            </select>
          </div>
          <div className="sm:col-span-2">
            <button
              type="submit"
              disabled={updateOrg.isPending}
              className="rounded-lg bg-ledger-green px-6 py-2 text-sm font-medium text-white hover:bg-ledger-green/90 disabled:opacity-50"
            >
              {updateOrg.isPending ? t("common_loading") : t("org_save_changes")}
            </button>
          </div>
        </form>
      </div>

      {/* Entities */}
      <div className="rounded-xl border border-gray-200 bg-white shadow-sm">
        <div className="flex items-center justify-between border-b border-gray-200 px-6 py-4">
          <h2 className="text-lg font-semibold text-gray-900">{t("org_entities")}</h2>
          <button
            onClick={() => setShowEntityModal(true)}
            className="flex items-center gap-2 rounded-lg bg-ledger-green px-4 py-2 text-sm font-medium text-white hover:bg-ledger-green/90"
          >
            <Plus className="h-4 w-4" /> {t("org_add_entity")}
          </button>
        </div>
        <div className="divide-y divide-gray-50">
          {entities.map((entity) => (
            <div key={entity.id} className="flex items-center justify-between px-6 py-4">
              <div>
                <p className="font-medium text-gray-900">{entity.name}</p>
                <p className="text-sm text-gray-500">
                  {entity.jurisdiction} · {entity.base_currency}
                </p>
              </div>
              <div className="flex gap-2">
                <button
                  type="button"
                  className="rounded p-1.5 text-gray-400 hover:bg-gray-100 hover:text-gray-600 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ledger-green"
                  aria-label={t("common_edit")}
                  title={t("common_edit")}
                >
                  <Pencil className="h-4 w-4" />
                </button>
              </div>
            </div>
          ))}
          {entities.length === 0 && (
            <p className="px-6 py-8 text-center text-sm text-gray-500">{t("common_loading")}</p>
          )}
        </div>
      </div>

      {/* Entity Modal */}
      {showEntityModal && (
        <div className="fixed inset-0 z-50 flex items-center justify-center bg-black/50">
          <div className="w-full max-w-md rounded-xl bg-white p-6 shadow-xl">
            <h3 className="mb-4 text-lg font-semibold text-gray-900">{t("org_add_entity")}</h3>
            <form onSubmit={handleCreateEntity} className="space-y-4">
              <div>
                <label className="mb-1 block text-sm font-medium text-gray-700">{t("common_name")}</label>
                <input
                  value={entityForm.name}
                  onChange={(e) => setEntityForm((f) => ({ ...f, name: e.target.value }))}
                  required
                  className="w-full rounded-lg border border-gray-300 px-3 py-2 text-sm"
                />
              </div>
              <div>
                <label className="mb-1 block text-sm font-medium text-gray-700">{t("common_jurisdiction")}</label>
                <select
                  value={entityForm.jurisdiction}
                  onChange={(e) => setEntityForm((f) => ({ ...f, jurisdiction: e.target.value }))}
                  className="w-full rounded-lg border border-gray-300 px-3 py-2 text-sm"
                >
                  {jurisdictions.map((j) => (
                    <option key={j.code} value={j.code}>
                      {j.name}
                    </option>
                  ))}
                </select>
              </div>
              <div>
                <label className="mb-1 block text-sm font-medium text-gray-700">{t("common_currency")}</label>
                <select
                  value={entityForm.base_currency}
                  onChange={(e) => setEntityForm((f) => ({ ...f, base_currency: e.target.value }))}
                  className="w-full rounded-lg border border-gray-300 px-3 py-2 text-sm"
                >
                  {currencies.map((c) => (
                    <option key={c.code} value={c.code}>
                      {c.symbol} {c.name}
                    </option>
                  ))}
                </select>
              </div>
              <div className="flex gap-3">
                <button
                  type="submit"
                  disabled={createEntity.isPending}
                  className="flex-1 rounded-lg bg-ledger-green py-2 text-sm font-medium text-white hover:bg-ledger-green/90 disabled:opacity-50"
                >
                  {t("common_create")}
                </button>
                <button
                  type="button"
                  onClick={() => setShowEntityModal(false)}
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
