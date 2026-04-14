import { useState } from "react";
import { Link, useNavigate } from "react-router-dom";
import { BookOpen } from "lucide-react";
import { api, ApiError } from "@/lib/api/client";
import { useAuthStore } from "@/lib/stores/auth-store";
import type { AuthResponse } from "@/types";

export function RegisterPage() {
  const [name, setName] = useState("");
  const [organisationName, setOrganisationName] = useState("");
  const [entityName, setEntityName] = useState("");
  const [email, setEmail] = useState("");
  const [password, setPassword] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [submitting, setSubmitting] = useState(false);
  const navigate = useNavigate();
  const { setSession } = useAuthStore();

  async function handleSubmit(e: React.FormEvent) {
    e.preventDefault();
    setSubmitting(true);
    setError(null);
    try {
      const response = await api.post<AuthResponse>("/auth/register", {
        full_name: name,
        organisation_name: organisationName,
        entity_name: entityName || organisationName,
        email,
        password,
        country_code: "US",
        base_currency: "USD",
      });
      setSession(response);
      navigate("/dashboard");
    } catch (err) {
      setError(err instanceof ApiError ? String((err.body as { detail?: string } | null)?.detail ?? err.message) : "Unable to create account");
    } finally {
      setSubmitting(false);
    }
  }

  return (
    <div className="flex min-h-screen items-center justify-center bg-gray-50 px-4">
      <div className="w-full max-w-md">
        <div className="mb-8 flex items-center justify-center gap-2">
          <BookOpen className="h-8 w-8 text-ledger-green" />
          <h1 className="text-2xl font-bold text-gray-900">LedgerMind</h1>
        </div>
        <form onSubmit={handleSubmit} className="rounded-xl border border-gray-200 bg-white p-8 shadow-sm">
          <h2 className="mb-6 text-xl font-semibold text-gray-900">Create Account</h2>
          <div className="space-y-4">
            <div>
              <label className="mb-1 block text-sm font-medium text-gray-700">Full Name</label>
              <input type="text" value={name} onChange={(e) => setName(e.target.value)} required className="w-full rounded-lg border border-gray-300 px-3 py-2 text-sm focus:border-ledger-green focus:outline-none focus:ring-1 focus:ring-ledger-green" />
            </div>
            <div>
              <label className="mb-1 block text-sm font-medium text-gray-700">Organisation</label>
              <input type="text" value={organisationName} onChange={(e) => setOrganisationName(e.target.value)} required className="w-full rounded-lg border border-gray-300 px-3 py-2 text-sm focus:border-ledger-green focus:outline-none focus:ring-1 focus:ring-ledger-green" />
            </div>
            <div>
              <label className="mb-1 block text-sm font-medium text-gray-700">Primary Entity</label>
              <input type="text" value={entityName} onChange={(e) => setEntityName(e.target.value)} placeholder="Defaults to organisation name" className="w-full rounded-lg border border-gray-300 px-3 py-2 text-sm focus:border-ledger-green focus:outline-none focus:ring-1 focus:ring-ledger-green" />
            </div>
            <div>
              <label className="mb-1 block text-sm font-medium text-gray-700">Email</label>
              <input type="email" value={email} onChange={(e) => setEmail(e.target.value)} required className="w-full rounded-lg border border-gray-300 px-3 py-2 text-sm focus:border-ledger-green focus:outline-none focus:ring-1 focus:ring-ledger-green" />
            </div>
            <div>
              <label className="mb-1 block text-sm font-medium text-gray-700">Password</label>
              <input type="password" value={password} onChange={(e) => setPassword(e.target.value)} required minLength={8} className="w-full rounded-lg border border-gray-300 px-3 py-2 text-sm focus:border-ledger-green focus:outline-none focus:ring-1 focus:ring-ledger-green" />
            </div>
          </div>
          {error && <p className="mt-4 rounded-lg bg-red-50 px-3 py-2 text-sm text-red-700">{error}</p>}
          <button type="submit" disabled={submitting} className="mt-6 w-full rounded-lg bg-ledger-green px-4 py-2.5 text-sm font-medium text-white hover:bg-ledger-green/90 disabled:opacity-60">
            {submitting ? "Creating account..." : "Create Account"}
          </button>
          <p className="mt-4 text-center text-sm text-gray-500">Already have an account? <Link to="/login" className="text-ledger-green hover:underline">Sign In</Link></p>
        </form>
      </div>
    </div>
  );
}
