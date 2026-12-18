import { useSyncExternalStore } from "react";
import { en, type MessageKey, type Messages } from "./en";
import { bn } from "./bn";

export type { MessageKey, Messages };
export type Lang = "en" | "bn";

export const catalogs: Record<Lang, Messages> = { en, bn };
/** Text direction per language; both current languages are LTR, kept for later RTL ones. */
export const direction: Record<Lang, "ltr" | "rtl"> = { en: "ltr", bn: "ltr" };
export const languageNames: Record<Lang, string> = { en: "English", bn: "বাংলা" };

export type Params = Record<string, string | number>;

export function translate(lang: Lang, key: MessageKey, params?: Params): string {
  const raw = catalogs[lang][key] ?? en[key] ?? key;
  if (!params) return raw;
  return raw.replace(/\{(\w+)\}/g, (m, k: string) => (k in params ? String(params[k]) : m));
}

let current: Lang = "en";
const subs = new Set<() => void>();

export function getLang(): Lang {
  return current;
}
export function setLang(l: Lang) {
  if (l === current) return;
  current = l;
  if (typeof document !== "undefined") {
    document.documentElement.lang = l;
    document.documentElement.dir = direction[l];
  }
  subs.forEach((s) => s());
}

/** t() bound to the active language; components re-render when it changes. */
export function useT() {
  const lang = useSyncExternalStore(
    (cb) => {
      subs.add(cb);
      return () => subs.delete(cb);
    },
    getLang,
    getLang,
  );
  return { lang, t: (key: MessageKey, params?: Params) => translate(lang, key, params) };
}
