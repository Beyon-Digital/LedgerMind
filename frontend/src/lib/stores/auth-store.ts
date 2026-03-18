import { create } from "zustand";
import { persist } from "zustand/middleware";
import type { User, Organisation, LegalEntity } from "@/types";

interface AuthState {
  user: User | null;
  organisation: Organisation | null;
  activeEntity: LegalEntity | null;
  token: string | null;
  setUser: (user: User | null) => void;
  setOrganisation: (org: Organisation | null) => void;
  setActiveEntity: (entity: LegalEntity | null) => void;
  setToken: (token: string | null) => void;
  logout: () => void;
}

export const useAuthStore = create<AuthState>()(
  persist(
    (set) => ({
      user: null,
      organisation: null,
      activeEntity: null,
      token: null,
      setUser: (user) => set({ user }),
      setOrganisation: (org) => set({ organisation: org }),
      setActiveEntity: (entity) => set({ activeEntity: entity }),
      // Synced to localStorage so the stateless API client can read the token directly
      setToken: (token) => {
        if (token) {
          localStorage.setItem("ledgermind_token", token);
        } else {
          localStorage.removeItem("ledgermind_token");
        }
        set({ token });
      },
      logout: () => {
        localStorage.removeItem("ledgermind_token");
        localStorage.removeItem("ledgermind_refresh_token");
        set({ user: null, organisation: null, activeEntity: null, token: null });
      },
    }),
    { name: "ledgermind-auth" },
  ),
);
