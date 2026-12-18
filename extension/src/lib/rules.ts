import type { Settings } from "./settings";

export interface DownloadCandidate {
  url: string;
  /** Browser-reported file name or path, may be empty. */
  filename?: string;
  /** Bytes; -1 or 0 or undefined when unknown. */
  fileSize?: number;
}

export type SkipReason = "disabled" | "unsupported-scheme" | "extension" | "site" | "too-small";

/** Hosts we never treat as video sources (Chrome Web Store policy). */
export const BLOCKED_MEDIA_HOSTS = ["youtube.com", "youtube-nocookie.com", "googlevideo.com", "youtu.be"];

export function hostOf(url: string): string | null {
  try {
    return new URL(url).hostname.toLowerCase();
  } catch {
    return null;
  }
}

export function hostMatches(host: string, pattern: string): boolean {
  const p = pattern.trim().toLowerCase().replace(/^\*\./, "").replace(/^\./, "");
  if (!p) return false;
  return host === p || host.endsWith("." + p);
}

export function isBlockedMediaHost(url: string | undefined): boolean {
  if (!url) return false;
  const h = hostOf(url);
  return !!h && BLOCKED_MEDIA_HOSTS.some((b) => hostMatches(h, b));
}

export function extensionOf(nameOrUrl: string): string {
  let s = nameOrUrl;
  try {
    if (/^[a-z][a-z0-9+.-]*:\/\//i.test(s)) s = decodeURIComponent(new URL(s).pathname);
  } catch {
    /* keep raw */
  }
  const base = s.split(/[\\/]/).pop() ?? "";
  const i = base.lastIndexOf(".");
  return i > 0 && i < base.length - 1 ? base.slice(i + 1).toLowerCase() : "";
}

/** Returns why this download should be left to the browser, or null to catch it. */
export function skipReason(d: DownloadCandidate, s: Settings): SkipReason | null {
  if (!s.enabled) return "disabled";
  const host = (() => {
    try {
      const u = new URL(d.url);
      return u.protocol === "http:" || u.protocol === "https:" ? u.hostname.toLowerCase() : null;
    } catch {
      return null;
    }
  })();
  if (host === null) return "unsupported-scheme";
  if (s.skipSites.some((p) => hostMatches(host, p))) return "site";
  const exts = new Set(s.skipExtensions);
  if (exts.size) {
    const e = extensionOf(d.filename || "") || extensionOf(d.url);
    if (e && exts.has(e)) return "extension";
  }
  if (s.minSizeBytes > 0 && d.fileSize !== undefined && d.fileSize > 0 && d.fileSize < s.minSizeBytes) return "too-small";
  return null;
}
