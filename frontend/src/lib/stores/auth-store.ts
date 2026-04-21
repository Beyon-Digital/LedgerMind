import { create } from "zustand";
import { persist } from "zustand/middleware";
import type { FeatureFlags, LegalEntity, Organisation, User } from "@/types";

interface AuthState {
  user: User | null;
  organisation: Organisation | null;
  activeEntity: LegalEntity | null;
  token: string | null;
  featureFlags: FeatureFlags | null;
  subscriptionTier: string | null;
  setUser: (user: User | null) => void;
  setOrganisation: (org: Organisation | null) => void;
  setActiveEntity: (entity: LegalEntity | null) => void;
  setToken: (token: string | null) => void;
  setSession: (payload: { access_token: string; refresh_token: string; user: User; organisation: Organisation; subscription_tier?: string; feature_flags?: FeatureFlags }) => void;
  logout: () => void;
  hasFeature: (feature: keyof FeatureFlags) => boolean;
}

export const useAuthStore = create<AuthState>()(
  persist(
    (set, get) => ({
      user: null,
      organisation: null,
      activeEntity: null,
      token: null,
      featureFlags: null,
      subscriptionTier: null,
      setUser: (user) => set({ user }),
      setOrganisation: (organisation) => set({ organisation }),
      setActiveEntity: (activeEntity) => set({ activeEntity }),
      setToken: (token) => {
        if (token) {
          localStorage.setItem("ledgermind_token", token);
        } else {
          localStorage.removeItem("ledgermind_token");
        }
        set({ token });
      },
      setSession: ({ access_token, refresh_token, user, organisation, subscription_tier, feature_flags }) => {
        localStorage.setItem("ledgermind_token", access_token);
        localStorage.setItem("ledgermind_refresh_token", refresh_token);
        set({
          token: access_token,
          user,
          organisation,
          activeEntity: organisation.entities[0] ?? null,
          featureFlags: feature_flags ?? null,
          subscriptionTier: subscription_tier ?? null,
        });
      },
      logout: () => {
        localStorage.removeItem("ledgermind_token");
        localStorage.removeItem("ledgermind_refresh_token");
        set({ user: null, organisation: null, activeEntity: null, token: null, featureFlags: null, subscriptionTier: null });
      },
      hasFeature: (feature) => {
        const flags = get().featureFlags;
        if (!flags) return false;
        return flags[feature] === true;
      },
    }),
    { name: "ledgermind-auth" },
  ),
);
