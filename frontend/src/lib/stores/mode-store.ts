import { create } from "zustand";
import { persist } from "zustand/middleware";

interface ModeState {
  simpleMode: boolean;
  toggleMode: () => void;
  setSimpleMode: (value: boolean) => void;
}

export const useModeStore = create<ModeState>()(
  persist(
    (set) => ({
      simpleMode: true,
      toggleMode: () => set((state) => ({ simpleMode: !state.simpleMode })),
      setSimpleMode: (value: boolean) => set({ simpleMode: value }),
    }),
    { name: "ledgermind-mode" },
  ),
);
