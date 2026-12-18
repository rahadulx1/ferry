const UNITS = ["B", "KB", "MB", "GB", "TB"];

function num(n: number, digits: number, locale?: string): string {
  return new Intl.NumberFormat(locale, { minimumFractionDigits: digits, maximumFractionDigits: digits }).format(n);
}

/** 1024-based sizes: 1536 -> "1.50 KB". Unknown sizes render as an em dash. */
export function formatSize(bytes: number | null | undefined, locale?: string): string {
  if (bytes == null || !Number.isFinite(bytes) || bytes < 0) return "—";
  let v = bytes;
  let u = 0;
  while (v >= 1024 && u < UNITS.length - 1) {
    v /= 1024;
    u++;
  }
  return `${num(v, u === 0 ? 0 : u >= 3 ? 2 : v >= 100 ? 0 : 1, locale)} ${UNITS[u]}`;
}

export function formatSpeed(bps: number, locale?: string): string {
  return bps > 0 ? `${formatSize(bps, locale)}/s` : "";
}

/** Remaining time: "45s", "3m 12s", "1h 02m", "2d 3h". Unknown -> em dash. */
export function formatEta(seconds: number | null | undefined): string {
  if (seconds == null || !Number.isFinite(seconds) || seconds < 0) return "—";
  const s = Math.round(seconds);
  if (s < 60) return `${s}s`;
  if (s < 3600) return `${Math.floor(s / 60)}m ${String(s % 60).padStart(2, "0")}s`;
  if (s < 86400) return `${Math.floor(s / 3600)}h ${String(Math.floor((s % 3600) / 60)).padStart(2, "0")}m`;
  return `${Math.floor(s / 86400)}d ${Math.floor((s % 86400) / 3600)}h`;
}

/** Seconds left for a download, or null if it cannot be estimated. */
export function etaSeconds(size: number | null, downloaded: number, speedBps: number): number | null {
  if (size == null || speedBps <= 0) return null;
  return Math.max(0, (size - downloaded) / speedBps);
}

export function percent(size: number | null, downloaded: number): number {
  if (!size || size <= 0) return 0;
  return Math.min(100, Math.max(0, (downloaded / size) * 100));
}

export function formatDateTime(ms: number | null | undefined, locale?: string): string {
  if (!ms) return "";
  return new Intl.DateTimeFormat(locale, { month: "short", day: "numeric", hour: "2-digit", minute: "2-digit" }).format(new Date(ms));
}
