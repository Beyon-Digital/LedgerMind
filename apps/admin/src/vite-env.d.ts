/// <reference types="vite/client" />

interface ImportMetaEnv {
  readonly VITE_API_URL?: string;
  readonly VITE_AUTH_ISSUER_URL?: string;
  readonly VITE_AUTH_CLIENT_ID?: string;
  readonly VITE_AUTH_AUDIENCE?: string;
  /** Development only. Ignored (and stripped) in production builds. */
  readonly VITE_ADMIN_DEV_TOKEN?: string;
}
