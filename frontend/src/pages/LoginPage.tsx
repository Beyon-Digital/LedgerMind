import { useState } from "react";
import { Link, useNavigate } from "react-router-dom";
import { BookOpen } from "lucide-react";
import { useAuthStore } from "@/lib/stores/auth-store";

export function LoginPage() {
  const [email, setEmail] = useState("");
  const [password, setPassword] = useState("");
  const navigate = useNavigate();
  const { setToken, setUser } = useAuthStore();

  function handleSubmit(e: React.FormEvent) {
    e.preventDefault();
    // TODO: integrate with backend auth API
    setToken("demo-token");
    setUser({ id: "1", email, name: "Demo User", role: "admin", orgId: "org-1" });
    navigate("/dashboard");
  }

  return (
    <div className="flex min-h-screen items-center justify-center bg-gray-50 px-4">
      <div className="w-full max-w-md">
        <div className="flex items-center justify-center gap-2 mb-8">
          <BookOpen className="h-8 w-8 text-ledger-green" />
          <h1 className="text-2xl font-bold text-gray-900">LedgerMind</h1>
        </div>
        <form onSubmit={handleSubmit} className="rounded-xl border border-gray-200 bg-white p-8 shadow-sm">
          <h2 className="text-xl font-semibold text-gray-900 mb-6">Sign In</h2>
          <div className="space-y-4">
            <div>
              <label className="block text-sm font-medium text-gray-700 mb-1">Email</label>
              <input type="email" value={email} onChange={(e) => setEmail(e.target.value)} required
                className="w-full rounded-lg border border-gray-300 px-3 py-2 text-sm focus:border-ledger-green focus:outline-none focus:ring-1 focus:ring-ledger-green" />
            </div>
            <div>
              <label className="block text-sm font-medium text-gray-700 mb-1">Password</label>
              <input type="password" value={password} onChange={(e) => setPassword(e.target.value)} required
                className="w-full rounded-lg border border-gray-300 px-3 py-2 text-sm focus:border-ledger-green focus:outline-none focus:ring-1 focus:ring-ledger-green" />
            </div>
          </div>
          <button type="submit" className="mt-6 w-full rounded-lg bg-ledger-green px-4 py-2.5 text-sm font-medium text-white hover:bg-ledger-green/90">
            Sign In
          </button>
          <p className="mt-4 text-center text-sm text-gray-500">
            Don't have an account? <Link to="/register" className="text-ledger-green hover:underline">Register</Link>
          </p>
        </form>
      </div>
    </div>
  );
}
