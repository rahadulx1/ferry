export interface Settings {
  enabled: boolean;
  bypassAlt: boolean;
  /** Lower-case extensions without the dot. */
  skipExtensions: string[];
  /** Host patterns: "example.com" (also subdomains) or "*.example.com". */
  skipSites: string[];
  /** Skip downloads with a known size below this. 0 = off. */
  minSizeBytes: number;
}

export const DEFAULT_SETTINGS: Settings = {
  enabled: true,
  bypassAlt: true,
  skipExtensions: [],
  skipSites: [],
  minSizeBytes: 0,
};

const strList = (v: unknown): string[] =>
  Array.isArray(v) ? v.filter((x): x is string => typeof x === "string").map((s) => s.trim()).filter(Boolean) : [];

/** Coerce whatever is in storage into valid settings. */
export function normalizeSettings(raw: unknown): Settings {
  const r = (raw && typeof raw === "object" ? raw : {}) as Record<string, unknown>;
  const min = typeof r.minSizeBytes === "number" && Number.isFinite(r.minSizeBytes) && r.minSizeBytes > 0 ? Math.floor(r.minSizeBytes) : 0;
  return {
    enabled: typeof r.enabled === "boolean" ? r.enabled : DEFAULT_SETTINGS.enabled,
    bypassAlt: typeof r.bypassAlt === "boolean" ? r.bypassAlt : DEFAULT_SETTINGS.bypassAlt,
    skipExtensions: strList(r.skipExtensions).map((e) => e.replace(/^\*?\./, "").toLowerCase()),
    skipSites: strList(r.skipSites).map((s) => s.toLowerCase()),
    minSizeBytes: min,
  };
}

export function parseLines(text: string): string[] {
  return text.split(/[\n,]+/).map((s) => s.trim()).filter(Boolean);
}
