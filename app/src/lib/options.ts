import type { CoreSettings, Prefs } from "../api/types";
import { DEFAULT_PREFS } from "../api/types";

export type OptionsTab = "general" | "fileTypes" | "saveTo" | "downloads" | "connection" | "proxy" | "sites" | "sounds" | "browser";
export const OPTION_TABS: OptionsTab[] = ["general", "fileTypes", "saveTo", "downloads", "connection", "proxy", "sites", "sounds", "browser"];

export interface Draft {
  core: CoreSettings;
  prefs: Prefs;
  /** Manual proxy address while editing; only used when proxyMode is "manual". */
  proxyUrl: string;
  speedLimitKb: number;
}

export function toDraft(core: CoreSettings, prefs: Prefs): Draft {
  return {
    core: { ...core },
    prefs: { ...prefs },
    proxyUrl: core.proxy ?? "",
    speedLimitKb: Math.round(core.speedLimit / 1024),
  };
}

/** Validation errors keyed by field; empty object = valid. */
export function validateDraft(d: Draft): Record<string, true> {
  const e: Record<string, true> = {};
  const int = (n: number, lo: number, hi: number) => Number.isInteger(n) && n >= lo && n <= hi;
  if (!int(d.core.connections, 1, 32)) e.connections = true;
  if (!int(d.core.maxParallel, 1, 32)) e.maxParallel = true;
  if (!int(d.core.perHostCap, 1, 32)) e.perHostCap = true;
  if (!Number.isFinite(d.speedLimitKb) || d.speedLimitKb < 0) e.speedLimit = true;
  if (!d.core.downloadDir.trim()) e.downloadDir = true;
  if (d.prefs.proxyMode === "manual" && !/^(https?|socks5h?):\/\/[^\s/]+(:\d+)?\/?$/i.test(d.proxyUrl.trim())) e.proxyUrl = true;
  if (!Number.isFinite(d.prefs.minFileSizeKb) || d.prefs.minFileSizeKb < 0) e.minFileSizeKb = true;
  return e;
}

/** Fold a draft back into the two persisted shapes. */
export function fromDraft(d: Draft): { core: CoreSettings; prefs: Prefs } {
  return {
    core: {
      ...d.core,
      speedLimit: Math.round(d.speedLimitKb * 1024),
      proxy: d.prefs.proxyMode === "manual" ? d.proxyUrl.trim() : null,
      userAgent: d.core.userAgent?.trim() ? d.core.userAgent.trim() : null,
    },
    prefs: d.prefs,
  };
}

/** Reset one tab to defaults (engine defaults are taken from `base`). */
export function resetTab(d: Draft, tab: OptionsTab, base: CoreSettings): Draft {
  const p = DEFAULT_PREFS;
  const pick = <K extends keyof Prefs>(...keys: K[]): Partial<Prefs> => Object.fromEntries(keys.map((k) => [k, p[k]])) as Partial<Prefs>;
  switch (tab) {
    case "general": return { ...d, prefs: { ...d.prefs, ...pick("theme", "language", "closeToTray", "startWithSystem", "showCompleteDialog") } };
    case "fileTypes": return { ...d, prefs: { ...d.prefs, extraExtensions: {} } };
    case "saveTo": return { ...d, core: { ...d.core, downloadDir: base.downloadDir }, prefs: { ...d.prefs, saveTo: {} } };
    case "downloads": return { ...d, speedLimitKb: 0, core: { ...d.core, maxParallel: 4, connections: 8 } };
    case "connection": return { ...d, core: { ...d.core, perHostCap: 8, userAgent: null } };
    case "proxy": return { ...d, proxyUrl: "", prefs: { ...d.prefs, proxyMode: "system" } };
    case "sites": return { ...d, prefs: { ...d.prefs, siteLogins: [] } };
    case "sounds": return { ...d, prefs: { ...d.prefs, ...pick("soundOnComplete", "soundOnError") } };
    case "browser": return { ...d, prefs: { ...d.prefs, ...pick("integrationEnabled", "integrationOverrideKey", "minFileSizeKb") } };
  }
}
