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
  setSession: (payload: { access_token: string; refresh_token: string; user: User; organisation: Organisation }) => void;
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
      setSession: ({ access_token, refresh_token, user, organisation }) => {
        localStorage.setItem("ledgermind_token", access_token);
        localStorage.setItem("ledgermind_refresh_token", refresh_token);
        set({
          token: access_token,
          user,
          organisation,
          activeEntity: organisation.entities[0] ?? null,
        });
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
