import { defineStore } from "pinia";

export type ThemePreference = "system" | "light" | "dark";

const STORAGE_KEY = "fritzbox-app-theme";

function applyResolvedTheme(pref: ThemePreference) {
  const prefersDark =
    typeof window !== "undefined" &&
    window.matchMedia("(prefers-color-scheme: dark)").matches;
  const resolved = pref === "system" ? (prefersDark ? "dark" : "light") : pref;
  document.documentElement.setAttribute("data-theme", resolved);
}

export const useThemeStore = defineStore("theme", {
  state: () => ({
    preference: "system" as ThemePreference,
  }),

  actions: {
    init() {
      const saved = localStorage.getItem(STORAGE_KEY);
      if (saved === "system" || saved === "light" || saved === "dark") {
        this.preference = saved;
      }
      applyResolvedTheme(this.preference);

      const media = window.matchMedia("(prefers-color-scheme: dark)");
      media.addEventListener("change", () => {
        if (this.preference === "system") {
          applyResolvedTheme("system");
        }
      });
    },

    setPreference(pref: ThemePreference) {
      this.preference = pref;
      localStorage.setItem(STORAGE_KEY, pref);
      applyResolvedTheme(pref);
    },
  },
});
