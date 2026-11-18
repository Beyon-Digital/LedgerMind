import { useCallback, useEffect } from "react";

import { QueryClient, QueryClientProvider, MutationCache, QueryCache } from "@tanstack/react-query";
import { ApiError, configureClientEnvironment } from "@finops/api-client";
import { LayerProvider } from "@astryxdesign/core/Layer";
import { LinkProvider } from "@astryxdesign/core/Link";
import { Theme } from "@astryxdesign/core/theme";

import { ToastBridge } from "@/components/ToastBridge";
import { errorMessage } from "@/lib/admin-api";
import { adminConfig } from "@/lib/config";
import {
  type SignOutOptions,
  expireSession,
  getAccessToken,
  listenForRemoteSignOut,
  onSessionCleared,
  sessionExpired,
  signOut,
  useAccessToken,
  useAuthPhase,
} from "@/lib/auth";
import { notifyError, notifySuccess } from "@/lib/notify";
import { useBreakpoint } from "@/lib/breakpoint";
import { RouterLink, useLocation } from "@/lib/router";
import { useThemeMode } from "@/lib/theme-mode";
import { useMe } from "@/lib/queries";
import { ledgermindTheme } from "@/themes/ledgermind/ledgermind";

import {
  CallbackScreen,
  LoadingScreen,
  NotAdminScreen,
  SessionErrorScreen,
  SessionExpiredScreen,
  SignInScreen,
  SignedOutScreen,
  SigningOutScreen,
  UNCONFIRMED_MESSAGE,
} from "./AuthScreens";
import { Shell } from "./Shell";

/** Wire the shared API client to this app's token and API base URL. */
export function configureApi(fetchImpl?: typeof fetch): void {
  configureClientEnvironment({
    apiBaseUrl: () => adminConfig().apiUrl,
    getAccessToken,
    getTenantId: () => null,
    ...(fetchImpl ? { fetchImpl } : {}),
  });
}

export function createQueryClient(options: { retry?: boolean } = {}): QueryClient {
  const isUnauthenticated = (error: unknown) => error instanceof ApiError && error.status === 401;
  // A rejected token ends the session; the gate then shows the session-expired screen.
  const onError = (error: unknown) => {
    if (isUnauthenticated(error)) expireSession();
  };
  return new QueryClient({
    queryCache: new QueryCache({ onError }),
    mutationCache: new MutationCache({
      onError: (error, _variables, _context, mutation) => {
        onError(error);
        if (isUnauthenticated(error) || mutation.meta?.inlineError) return;
        const lead = mutation.meta?.toast?.failure ?? "Could not save the change";
        const detail = errorMessage(error);
        notifyError(detail ? `${lead}. ${detail}` : lead);
      },
      onSuccess: (data, variables, _context, mutation) => {
        const success = mutation.meta?.toast?.success;
        if (!success) return;
        const message = typeof success === "function" ? success(data, variables) : success;
        if (typeof message === "string") notifySuccess(message);
        else notifyError(message.error);
      },
    }),
    defaultOptions: {
      queries: {
        refetchOnWindowFocus: false,
        retry: (count, error) =>
          options.retry === false
            ? false
            : !(error instanceof ApiError && error.status >= 400 && error.status < 500) &&
              count < 1,
      },
    },
  });
}

export function App({ queryClient }: { queryClient: QueryClient }) {
  const [themeMode, setThemeMode] = useThemeMode();
  const phone = useBreakpoint() === "phone";
  return (
    <Theme theme={ledgermindTheme} mode={themeMode}>
      {/* On phones toasts keep clear of the bottom tab bar and the sticky action bar. */}
      <LayerProvider inset={phone ? { blockEnd: "var(--toast-clear-bottom)" } : undefined}>
        <LinkProvider component={RouterLink}>
          <QueryClientProvider client={queryClient}>
            <ToastBridge />
            <AuthGate
              queryClient={queryClient}
              themeMode={themeMode}
              onThemeModeChange={setThemeMode}
            />
          </QueryClientProvider>
        </LinkProvider>
      </LayerProvider>
    </Theme>
  );
}

interface AuthGateProps {
  queryClient: QueryClient;
  themeMode: "system" | "light" | "dark";
  onThemeModeChange: (mode: "system" | "light" | "dark") => void;
}

/** Sign out, and say so in a toast when the server could not confirm the revocation. */
function useSignOut() {
  return useCallback((options?: SignOutOptions) => {
    void signOut(options).then((result) => {
      if (!result.revocationConfirmed && !result.redirected) {
        notifyError(UNCONFIRMED_MESSAGE, "signout-unconfirmed");
      }
    });
  }, []);
}

function AuthGate({ queryClient, themeMode, onThemeModeChange }: AuthGateProps) {
  const token = useAccessToken();
  const phase = useAuthPhase();
  const { pathname } = useLocation();

  useEffect(() => {
    // Never keep another session's data around: drop and cancel everything whenever the
    // session is cleared, whether by this tab, another tab or a rejected token.
    const clear = () => {
      void queryClient.cancelQueries();
      queryClient.clear();
    };
    return onSessionCleared(clear);
  }, [queryClient]);

  useEffect(() => {
    if (!token) queryClient.clear();
  }, [token, queryClient]);

  // Sign-outs in other tabs end this one too.
  useEffect(() => listenForRemoteSignOut(), []);

  if (phase === "signing-out") return <SigningOutScreen />;
  if (phase === "signed-out") return <SignedOutScreen />;
  if (pathname === "/auth/callback") return <CallbackScreen />;
  if (!token) return sessionExpired() ? <SessionExpiredScreen /> : <SignInScreen />;
  return (
    <SignedIn
      queryClient={queryClient}
      themeMode={themeMode}
      onThemeModeChange={onThemeModeChange}
    />
  );
}

function SignedIn({ themeMode, onThemeModeChange }: AuthGateProps) {
  const me = useMe();
  const handleSignOut = useSignOut();

  if (me.isPending) return <LoadingScreen />;
  if (me.isError) {
    if (me.error instanceof ApiError && me.error.status === 403) {
      // The admin revoke endpoint answers 403 for this account, so only the provider is asked.
      return <NotAdminScreen onSignOut={() => handleSignOut({ skipAdminRevoke: true })} />;
    }
    return (
      <SessionErrorScreen
        error={me.error}
        onRetry={() => void me.refetch()}
        onSignOut={() => handleSignOut()}
      />
    );
  }
  return (
    <Shell
      subject={me.data.subject}
      themeMode={themeMode}
      onThemeModeChange={onThemeModeChange}
      onSignOut={() => handleSignOut()}
    />
  );
}
