import { isBlockedMediaHost } from "./rules";

export type MediaKind = "hls" | "dash" | "file";

export interface MediaEntry {
  url: string;
  kind: MediaKind;
  contentType?: string;
  size?: number;
  time: number;
}

export interface MediaProbe {
  url: string;
  contentType?: string;
  contentLength?: number;
  /** URL of the page that made the request, if known. */
  pageUrl?: string;
}

const HLS_TYPES = ["application/vnd.apple.mpegurl", "application/x-mpegurl", "audio/mpegurl", "audio/x-mpegurl"];
const DASH_TYPES = ["application/dash+xml"];
/** Segment-ish types and extensions that are not standalone media. */
const SEGMENT_TYPES = ["video/mp2t", "video/iso.segment", "audio/aac"];
const SEGMENT_EXT = /\.(ts|m4s|aac|vtt|webvtt|cmfv|cmfa)(?:$|\?)/i;
const MIN_FILE_BYTES = 100 * 1024;

/** Classify a response as downloadable media, or null. Pure: no browser APIs. */
export function detectMedia(p: MediaProbe): MediaKind | null {
  if (isBlockedMediaHost(p.url) || isBlockedMediaHost(p.pageUrl)) return null;
  let path: string;
  try {
    const u = new URL(p.url);
    if (u.protocol !== "http:" && u.protocol !== "https:") return null;
    path = u.pathname.toLowerCase();
  } catch {
    return null;
  }
  const ct = (p.contentType ?? "").split(";")[0]!.trim().toLowerCase();
  if (path.endsWith(".m3u8") || HLS_TYPES.includes(ct)) return "hls";
  if (path.endsWith(".mpd") || DASH_TYPES.includes(ct)) return "dash";
  if (SEGMENT_TYPES.includes(ct) || SEGMENT_EXT.test(p.url)) return null;
  if (ct.startsWith("video/") || ct.startsWith("audio/")) {
    // Skip tiny ranged chunks and probes.
    if (p.contentLength !== undefined && p.contentLength > 0 && p.contentLength < MIN_FILE_BYTES) return null;
    return "file";
  }
  return null;
}

/** Add to a per-tab list: dedupe by URL, newest first, capped. */
export function addMediaEntry(list: MediaEntry[], e: MediaEntry, cap = 30): MediaEntry[] {
  const rest = list.filter((x) => x.url !== e.url);
  return [e, ...rest].slice(0, cap);
}

export interface Variant {
  url: string;
  bandwidth: number;
  resolution?: string;
  label: string;
}

export interface MasterPlaylist {
  variants: Variant[];
  /** True if the playlist uses DRM key systems; such streams are out of scope. */
  drm: boolean;
}

/** Parse an HLS playlist. If it is not a master playlist, `variants` is empty. */
export function parseMasterPlaylist(text: string, baseUrl: string): MasterPlaylist {
  const lines = text.split(/\r?\n/).map((l) => l.trim());
  const drm = lines.some(
    (l) =>
      l.startsWith("#EXT-X-KEY") || l.startsWith("#EXT-X-SESSION-KEY")
        ? /KEYFORMAT="(com\.apple\.streamingkeydelivery|com\.microsoft\.playready|urn:uuid:[^"]+)"|METHOD=SAMPLE-AES-CTR/i.test(l)
        : false,
  );
  const variants: Variant[] = [];
  for (let i = 0; i < lines.length; i++) {
    const l = lines[i]!;
    if (!l.startsWith("#EXT-X-STREAM-INF:")) continue;
    const bw = /(?:^|[:,])BANDWIDTH=(\d+)/.exec(l);
    const res = /RESOLUTION=(\d+x\d+)/.exec(l);
    let j = i + 1;
    while (j < lines.length && (lines[j] === "" || lines[j]!.startsWith("#"))) j++;
    const uri = lines[j];
    if (!uri) continue;
    let abs: string;
    try {
      abs = new URL(uri, baseUrl).toString();
    } catch {
      continue;
    }
    const bandwidth = bw ? Number(bw[1]) : 0;
    const height = res ? res[1]!.split("x")[1] : undefined;
    const label = height ? `${height}p` : bandwidth ? `${Math.round(bandwidth / 1000)} kbps` : "Auto";
    variants.push({ url: abs, bandwidth, resolution: res?.[1], label });
  }
  variants.sort((a, b) => b.bandwidth - a.bandwidth);
  return { variants, drm };
}
