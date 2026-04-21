import i18n from "i18next";
import { initReactI18next } from "react-i18next";
import en from "./locales/en";
import es from "./locales/es";
import de from "./locales/de";
import fr from "./locales/fr";
import hi from "./locales/hi";
import ar from "./locales/ar";

i18n.use(initReactI18next).init({
  resources: {
    en: { translation: en },
    es: { translation: es },
    de: { translation: de },
    fr: { translation: fr },
    hi: { translation: hi },
    ar: { translation: ar },
  },
  lng: (typeof localStorage !== "undefined" && localStorage.getItem("ledgermind_locale")) || "en",
  fallbackLng: "en",
  interpolation: { escapeValue: false },
});

export default i18n;
