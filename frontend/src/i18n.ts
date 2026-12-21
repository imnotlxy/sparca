import i18n from "i18next";
import { initReactI18next, useTranslation } from "react-i18next";
import en from "./locales/en.json";
import zh from "./locales/zh.json";

const resources = { en: { translation: en }, zh: { translation: zh } };
declare module "i18next" {
  interface CustomTypeOptions {
    resources: typeof resources.en;
    strictKeyChecks: true;
  }
}

void i18n
  .use(initReactI18next)
  .init({
    resources,
    lng: navigator.language,
    fallbackLng: "en",
    supportedLngs: Object.keys(resources),
    load: "languageOnly",
    interpolation: { escapeValue: false },
  });
export { i18n };
export const useT = () => useTranslation().t;
