import { useState, useEffect, useRef } from "react";
import { Link, useNavigate } from "react-router-dom";
import { BookOpen, Loader2 } from "lucide-react";
import { useTranslation } from "react-i18next";
import { api, ApiError } from "@/lib/api/client";
import { useAuthStore } from "@/lib/stores/auth-store";
import type { AuthResponse } from "@/types";

type Tab = "password" | "otp";

export function LoginPage() {
  const { t } = useTranslation();
  const [tab, setTab] = useState<Tab>("password");
  const [email, setEmail] = useState("");
  const [password, setPassword] = useState("");
  const [phone, setPhone] = useState("");
  const [otp, setOtp] = useState("");
  const [otpSent, setOtpSent] = useState(false);
  const [countdown, setCountdown] = useState(0);
  const [error, setError] = useState<string | null>(null);
  const [submitting, setSubmitting] = useState(false);
  const navigate = useNavigate();
  const { setSession } = useAuthStore();
  const timerRef = useRef<ReturnType<typeof setInterval> | null>(null);

  useEffect(() => {
    if (countdown > 0) {
      timerRef.current = setInterval(() => setCountdown((c) => c - 1), 1000);
    } else if (timerRef.current) {
      clearInterval(timerRef.current);
    }
    return () => {
      if (timerRef.current) clearInterval(timerRef.current);
    };
  }, [countdown]);

  async function handlePasswordLogin(e: React.FormEvent) {
    e.preventDefault();
    setSubmitting(true);
    setError(null);
    try {
      const response = await api.post<AuthResponse>("/auth/login", { email, password });
      setSession(response);
      navigate("/dashboard");
    } catch (err) {
      setError(
        err instanceof ApiError
          ? String((err.body as { detail?: string } | null)?.detail ?? err.message)
          : t("error_invalid_credentials"),
      );
    } finally {
      setSubmitting(false);
    }
  }

  async function handleSendOtp() {
    if (!phone || submitting) return;
    setSubmitting(true);
    setError(null);
    try {
      await api.post("/auth/otp/request", { phone, purpose: "login" });
      setOtpSent(true);
      setCountdown(60);
    } catch (err) {
      setError(
        err instanceof ApiError
          ? String((err.body as { detail?: string } | null)?.detail ?? err.message)
          : t("error_generic"),
      );
    } finally {
      setSubmitting(false);
    }
  }

  async function handleVerifyOtp(e: React.FormEvent) {
    e.preventDefault();
    setSubmitting(true);
    setError(null);
    try {
      const response = await api.post<AuthResponse>("/auth/otp/verify", { phone, otp, purpose: "login" });
      setSession(response);
      navigate("/dashboard");
    } catch (err) {
      setError(
        err instanceof ApiError
          ? String((err.body as { detail?: string } | null)?.detail ?? err.message)
          : t("error_otp_invalid"),
      );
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
        <div className="rounded-xl border border-gray-200 bg-white p-8 shadow-sm">
          <h2 className="mb-6 text-xl font-semibold text-gray-900">{t("auth_sign_in_title")}</h2>

          {/* Tabs */}
          <div className="mb-6 flex rounded-lg border border-gray-200 bg-gray-50 p-1">
            {(["password", "otp"] as Tab[]).map((tabKey) => (
              <button
                key={tabKey}
                type="button"
                onClick={() => {
                  setTab(tabKey);
                  setError(null);
                }}
                className={`flex-1 rounded-md py-1.5 text-sm font-medium transition-colors ${
                  tab === tabKey ? "bg-white text-gray-900 shadow-sm" : "text-gray-500 hover:text-gray-700"
                }`}
              >
                {t(tabKey === "password" ? "auth_otp_tab_password" : "auth_otp_tab_otp")}
              </button>
            ))}
          </div>

          {tab === "password" ? (
            <form onSubmit={handlePasswordLogin} className="space-y-4">
              <div>
                <label className="mb-1 block text-sm font-medium text-gray-700">{t("auth_email")}</label>
                <input
                  type="email"
                  value={email}
                  onChange={(e) => setEmail(e.target.value)}
                  required
                  className="w-full rounded-lg border border-gray-300 px-3 py-2 text-sm focus:border-ledger-green focus:outline-none focus:ring-1 focus:ring-ledger-green"
                />
              </div>
              <div>
                <label className="mb-1 block text-sm font-medium text-gray-700">{t("auth_password")}</label>
                <input
                  type="password"
                  value={password}
                  onChange={(e) => setPassword(e.target.value)}
                  required
                  className="w-full rounded-lg border border-gray-300 px-3 py-2 text-sm focus:border-ledger-green focus:outline-none focus:ring-1 focus:ring-ledger-green"
                />
              </div>
              {error && <p className="rounded-lg bg-red-50 px-3 py-2 text-sm text-red-700">{error}</p>}
              <button
                type="submit"
                disabled={submitting}
                className="flex w-full items-center justify-center gap-2 rounded-lg bg-ledger-green px-4 py-2.5 text-sm font-medium text-white hover:bg-ledger-green/90 disabled:opacity-60"
              >
                {submitting && <Loader2 className="h-4 w-4 animate-spin" />}
                {submitting ? t("auth_signing_in") : t("auth_sign_in")}
              </button>
            </form>
          ) : (
            <div className="space-y-4">
              <div>
                <label className="mb-1 block text-sm font-medium text-gray-700">{t("auth_phone")}</label>
                <div className="flex gap-2">
                  <input
                    type="tel"
                    value={phone}
                    onChange={(e) => setPhone(e.target.value)}
                    placeholder={t("auth_phone_placeholder")}
                    className="flex-1 rounded-lg border border-gray-300 px-3 py-2 text-sm focus:border-ledger-green focus:outline-none focus:ring-1 focus:ring-ledger-green"
                  />
                  <button
                    type="button"
                    onClick={handleSendOtp}
                    disabled={!phone || submitting || countdown > 0}
                    className="flex items-center justify-center gap-2 rounded-lg bg-ledger-green px-4 py-2 text-sm font-medium text-white hover:bg-ledger-green/90 disabled:opacity-60"
                  >
                    {submitting && <Loader2 className="h-4 w-4 animate-spin" />}
                    {countdown > 0
                      ? t("auth_resend_in", { seconds: countdown })
                      : otpSent
                      ? t("auth_resend_otp")
                      : submitting
                      ? t("auth_sending_otp")
                      : t("auth_send_otp")}
                  </button>
                </div>
              </div>
              {otpSent && (
                <form onSubmit={handleVerifyOtp} className="space-y-4">
                  <div>
                    <label className="mb-1 block text-sm font-medium text-gray-700">{t("auth_enter_otp")}</label>
                    <input
                      type="text"
                      value={otp}
                      onChange={(e) => {
                        const v = e.target.value.replace(/\D/g, "").slice(0, 6);
                        setOtp(v);
                      }}
                      maxLength={6}
                      pattern="[0-9]{6}"
                      className="w-full rounded-lg border border-gray-300 px-3 py-2 text-center text-xl font-mono tracking-[0.5em] focus:border-ledger-green focus:outline-none focus:ring-1 focus:ring-ledger-green"
                      placeholder="000000"
                    />
                  </div>
                  <button
                    type="submit"
                    disabled={otp.length < 6 || submitting}
                    className="flex w-full items-center justify-center gap-2 rounded-lg bg-ledger-green px-4 py-2.5 text-sm font-medium text-white hover:bg-ledger-green/90 disabled:opacity-60"
                  >
                    {submitting && <Loader2 className="h-4 w-4 animate-spin" />}
                    {submitting ? t("auth_verifying") : t("auth_verify_otp")}
                  </button>
                </form>
              )}
              {error && <p className="rounded-lg bg-red-50 px-3 py-2 text-sm text-red-700">{error}</p>}
            </div>
          )}

          <p className="mt-4 text-center text-sm text-gray-500">
            {t("auth_no_account")}{" "}
            <Link to="/register" className="text-ledger-green hover:underline">
              {t("auth_register_link")}
            </Link>
          </p>
        </div>
      </div>
    </div>
  );
}
